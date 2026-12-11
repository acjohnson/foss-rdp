#!/usr/bin/env python3
"""Static ARM64 release packaging/code-page audit. NOT macOS runtime verification."""
import argparse
import hashlib
import json
from pathlib import Path
import plistlib
import struct


def code_directory(data, blob, special_files=None):
    if len(blob) < 44:
        raise ValueError('truncated CodeDirectory')
    magic, length, version, flags, hashes, identifier, special, slots, limit = struct.unpack_from('>9I', blob)
    if magic != 0xfade0c02 or length != len(blob) or not flags & 2:
        raise ValueError('expected complete ad-hoc CodeDirectory')
    size, algorithm, _, exponent = struct.unpack_from('4B', blob, 36)
    if not 0 < exponent <= 20 or identifier >= len(blob):
        raise ValueError('invalid code signature metadata')
    if version >= 0x20300 and len(blob) >= 64 and not limit:
        limit = struct.unpack_from('>Q', blob, 56)[0]
    functions = {1: hashlib.sha1, 2: hashlib.sha256, 3: hashlib.sha256, 4: hashlib.sha384}
    if algorithm not in functions or size != (20 if algorithm in (1, 3) else functions[algorithm]().digest_size):
        raise ValueError('unsupported code signature hash')
    page = 1 << exponent
    if not 0 < limit <= len(data) or slots != (limit + page - 1) // page:
        raise ValueError('invalid signature page count/code limit')
    if hashes < special * size or hashes + slots * size > len(blob):
        raise ValueError('invalid code hash table bounds')
    for slot, content in (special_files or {}).items():
        if special < slot:
            raise ValueError('missing signed metadata slot')
        expected = functions[algorithm](content).digest()[:size]
        if expected != blob[hashes - slot * size:hashes - (slot - 1) * size]:
            raise ValueError('signed metadata hash mismatch')
    for index in range(slots):
        actual = functions[algorithm](data[index * page:min((index + 1) * page, limit)]).digest()[:size]
        if actual != blob[hashes + index * size:hashes + (index + 1) * size]:
            raise ValueError('code-page hash mismatch')
    return slots


def macho(data, special_files=None):
    if len(data) < 32 or data[:4] != b'\xcf\xfa\xed\xfe':
        raise ValueError('expected thin little-endian Mach-O 64')
    cpu, _, kind, count, command_bytes = struct.unpack_from('<5I', data, 4)
    if cpu != 0x100000c or kind not in (2, 6):
        raise ValueError('expected ARM64 executable/dylib')
    end, pos = 32 + command_bytes, 32
    if end > len(data):
        raise ValueError('truncated load commands')
    dependencies, rpaths, platform, signature = [], [], None, None
    for _ in range(count):
        if pos + 8 > end:
            raise ValueError('missing load command')
        cmd, size = struct.unpack_from('<II', data, pos)
        if size < 8 or pos + size > end:
            raise ValueError('invalid load command')
        def string_at(field):
            if field + 4 > size:
                raise ValueError('short string load command')
            offset = struct.unpack_from('<I', data, pos + field)[0]
            if not field + 4 <= offset < size:
                raise ValueError('invalid load-command string offset')
            text = data[pos + offset:pos + size]
            if b'\0' not in text:
                raise ValueError('unterminated load-command string')
            return text.split(b'\0', 1)[0].decode()
        if cmd in (0xc, 0x80000018, 0x8000001f, 0x80000023, 0x20):
            dependencies.append(string_at(8))
        elif cmd == 0x8000001c:
            rpaths.append(string_at(8))
        elif cmd == 0x32:
            if size < 24:
                raise ValueError('short build version')
            platform = struct.unpack_from('<I', data, pos + 8)[0]
        elif cmd == 0x24:
            platform = 1
        elif cmd == 0x1d:
            if size < 16:
                raise ValueError('short signature command')
            signature = struct.unpack_from('<II', data, pos + 8)
        pos += size
    if pos != end or platform != 1 or not signature:
        raise ValueError('missing macOS platform/signature or incomplete commands')
    offset, size = signature
    if offset < end or offset + size > len(data) or size < 12:
        raise ValueError('invalid embedded signature bounds')
    magic, length, count = struct.unpack_from('>III', data, offset)
    if magic != 0xfade0cc0 or length > size or 12 + count * 8 > length:
        raise ValueError('invalid embedded signature superblob')
    directories, pages = 0, 0
    for i in range(count):
        slot, relative = struct.unpack_from('>II', data, offset + 12 + i * 8)
        if relative < 12 + count * 8 or relative + 8 > length:
            raise ValueError('invalid embedded blob offset')
        blob_magic, blob_size = struct.unpack_from('>II', data, offset + relative)
        if blob_size < 8 or relative + blob_size > length:
            raise ValueError('invalid embedded blob length')
        if slot == 0 or 0x1000 <= slot <= 0x1005:
            if blob_magic != 0xfade0c02:
                raise ValueError('expected CodeDirectory slot')
            pages += code_directory(data, data[offset + relative:offset + relative + blob_size], special_files)
            directories += 1
    if not directories:
        raise ValueError('missing CodeDirectory')
    return {'architecture': 'arm64', 'platform': 'macos', 'filetype': kind,
            'dependencies': dependencies, 'rpaths': rpaths, 'verified_code_hash_slots': pages}


def audit(app):
    app = Path(app).resolve()
    info = plistlib.loads((app / 'Contents/Info.plist').read_bytes())
    if info.get('CFBundleExecutable') != 'foss_rdp_client' or info.get('CFBundlePackageType') != 'APPL':
        raise ValueError('unexpected app metadata')
    required = ['Contents/MacOS/foss_rdp_client',
                'Contents/Frameworks/libfoss_rdp_ffi.dylib',
                'Contents/Frameworks/FlutterMacOS.framework/Versions/A/FlutterMacOS',
                'Contents/Frameworks/App.framework/Versions/A/App',
                'Contents/Frameworks/App.framework/Versions/A/Resources/flutter_assets/AssetManifest.bin',
                'Contents/Resources/AppIcon.icns', 'Contents/Resources/LICENSE',
                'Contents/_CodeSignature/CodeResources']
    for path in required:
        if not (app / path).is_file() or not (app / path).stat().st_size:
            raise ValueError('missing release component: ' + path)
    framework_dir = app / 'Contents/Frameworks'
    binaries = {}
    for path in app.rglob('*'):
        if path.is_symlink():
            if not path.resolve().is_relative_to(app) or not path.exists():
                raise ValueError('escaping/broken bundle symlink')
            continue
        if not path.is_file():
            continue
        if path.suffix in ('.a', '.o', '.dill') or path.name in ('kernel_blob.bin', 'vm_snapshot_data', 'isolate_snapshot_data') or 'gen_snapshot' in path.name:
            raise ValueError('debug/build input shipped: ' + str(path))
        data = path.read_bytes()
        if data[:4] in (b'\x7fELF', b'\xca\xfe\xba\xbe', b'\xca\xfe\xba\xbf'):
            raise ValueError('ELF/unthinned fat binary shipped')
        if data[:4] == b'\xcf\xfa\xed\xfe':
            if path.parent.name == 'MacOS':
                bundle_base = path.parent.parent
                metadata = bundle_base / 'Info.plist'
            else:
                bundle_base = path.parent
                metadata = bundle_base / 'Resources/Info.plist'
            resources = bundle_base / '_CodeSignature/CodeResources'
            special_files = {}
            if metadata.is_file():
                special_files[1] = metadata.read_bytes()
            if resources.is_file():
                special_files[3] = resources.read_bytes()
                seal = plistlib.loads(resources.read_bytes())
                for name, entry in seal.get('files2', {}).items():
                    resource = bundle_base / name
                    if not resource.resolve().is_relative_to(app):
                        raise ValueError('escaping sealed resource')
                    if isinstance(entry, dict) and 'symlink' in entry:
                        if not resource.is_symlink() or resource.readlink().as_posix() != entry['symlink']:
                            raise ValueError('sealed symlink mismatch')
                    elif isinstance(entry, dict) and ('hash2' in entry or 'hash' in entry):
                        content = resource.read_bytes()
                        for key, digest in (('hash2', hashlib.sha256), ('hash', hashlib.sha1)):
                            if key in entry and digest(content).digest() != entry[key]:
                                raise ValueError('sealed resource hash mismatch')
            try:
                record = macho(data, special_files)
            except ValueError as error:
                raise ValueError(f'{path.relative_to(app)}: {error}') from error
            for dependency in record['dependencies']:
                if dependency.startswith(('/System/Library/', '/usr/lib/')) and '/darling/' not in dependency:
                    continue
                if dependency.startswith('@rpath/') and (framework_dir / dependency[7:]).is_file():
                    continue
                raise ValueError('non-system/unresolved dependency: ' + dependency)
            for rpath in record['rpaths']:
                if not rpath.startswith(('@executable_path/', '@loader_path/')):
                    raise ValueError('nonrelocatable rpath: ' + rpath)
            binaries[str(path.relative_to(app))] = record
    if len(binaries) != 4:
        raise ValueError('expected exactly runner, Flutter engine, App AOT, and Rust FFI binaries')
    return {'static_bundle_audit_passed': True, 'binaries': binaries,
            'arm64_runtime_tested': False, 'rendering_tested': False,
            'apple_codesign_or_gatekeeper_tested': False, 'notarized': False}


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('app', type=Path)
    parser.add_argument('output', type=Path)
    args = parser.parse_args()
    try:
        result = audit(args.app)
    except (ValueError, OSError, KeyError) as error:
        print(f'::error::Release bundle audit: {error}', flush=True)
        raise
    args.output.write_text(json.dumps(result, indent=2) + '\n')
    print(json.dumps(result, indent=2))
