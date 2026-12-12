#!/usr/bin/env python3
"""ARM64 executable/code-page/dependency audit; not macOS runtime certification."""
import argparse
import importlib.util
import json
from pathlib import Path
import struct

spec = importlib.util.spec_from_file_location('bundle_audit', Path(__file__).with_name('audit-release-bundle.py'))
bundle = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bundle)


def audit(directory):
    directory = Path(directory)
    results = {}
    for name in ('foss-rdp-client', 'foss-rdp-server'):
        path = directory / name
        if path.is_symlink() or not path.is_file() or not path.stat().st_mode & 0o111:
            raise ValueError('missing/non-executable native binary: ' + name)
        data = path.read_bytes()
        result = bundle.macho(data)
        if result['filetype'] != 2:
            raise ValueError('native CLI/server must be MH_EXECUTE, not static objects or dylibs')
        for dependency in result['dependencies']:
            if '..' in dependency.split('/') or not dependency.startswith(('/usr/lib/', '/System/Library/Frameworks/')):
                raise ValueError('non-system dependency: ' + dependency)
        if result['rpaths']:
            raise ValueError('unexpected executable runtime search paths')
        # Shipped ARM64 executables have one macOS 13+ deployment policy.
        position = 32
        minimums = []
        for _ in range(struct.unpack_from('<I', data, 16)[0]):
            command, size = struct.unpack_from('<2I', data, position)
            if command == 0x32:
                minimums.append(struct.unpack_from('<I', data, position + 12)[0])
            position += size
        if minimums != [13 << 16]:
            raise ValueError('unexpected deployment target')
        results[name] = result
    for name in ('README.md', 'LICENSE', 'BUILD-VALIDATION.md'):
        if not (directory / name).is_file() or not (directory / name).stat().st_size:
            raise ValueError('missing package documentation')
    if {p.name for p in directory.iterdir()} != {'foss-rdp-client', 'foss-rdp-server', 'README.md', 'LICENSE', 'BUILD-VALIDATION.md'}:
        raise ValueError('unexpected package files')
    return {'binaries': results, 'scope': 'ARM64 macOS executable/static signature audit; no ARM execution claim'}


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('directory', type=Path)
    parser.add_argument('report', type=Path)
    args = parser.parse_args()
    result = audit(args.directory)
    args.report.write_text(json.dumps(result, indent=2) + '\n')
    print('::notice::Native ARM64 macOS archive audit passed ' + json.dumps(result))
