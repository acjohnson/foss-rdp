#!/usr/bin/env python3
"""Fail closed on release inventory; used by PR dry-run and main publisher."""
import argparse
from pathlib import Path
import re

EVIDENCE = {'qualification-dependency-packages', 'resolved-cargo-lock', 'm4-stream-baseline', 'macos-linux-release-evidence',
            'ios-linux-release-evidence', 'macos-native-linux-evidence', 'client-screenshots', 'client-timing-evidence',
            'linux-audio-evidence', 'client-reconnect-evidence', 'android-build-diagnostics', 'rust-gl-reference', 'rust-viewer-evidence', 'encoder-tuning-evidence', 'encoder-parallelism-evidence', 'encoder-frame-skip-evidence', 'encoder-byte-budget-evidence', 'rust-decode-window-evidence', 'rust-frame-aware-evidence', 'qualification-shadow-evidence'}
EVIDENCE |= {'qualification-shadow-evidence-' + name for name in (
    'audio', 'rust-viewer', 'decode-window', 'frame-aware', 'encoder-byte-budget',
    'encoder-tuning', 'encoder-parallelism', 'encoder-frame-skip', 'flutter-pipeline')}
FIXED = {'foss-rdp-flutter-android.apk', 'foss-rdp-flutter-linux-x86_64.tar.gz',
         'foss-rdp-flutter-windows-x86_64.zip', 'foss-rdp-flutter-macos-arm64.zip',
         'foss-rdp-flutter-ios-unsigned.ipa'}


def collect(root):
    root = Path(root)
    files = sorted(path for path in root.rglob('*') if path.is_file()
                   and not EVIDENCE.intersection(path.relative_to(root).parts))
    names = [path.name for path in files]
    if len(names) != 9 or len(set(names)) != 9 or not FIXED <= set(names):
        raise ValueError('expected exactly nine distinct release assets, including the unsigned iOS IPA')
    rust = set(names) - FIXED
    versions = set()
    for platform, architecture, extension in (('linux', 'x86_64', 'tar.gz'), ('linux', 'aarch64', 'tar.gz'), ('windows', 'x86_64', 'zip'), ('macos', 'arm64', 'tar.gz')):
        matches = [re.fullmatch(r'foss-rdp-(.+)-' + platform + '-' + architecture + r'\.' + re.escape(extension), name) for name in rust]
        matches = [match for match in matches if match]
        if len(matches) != 1:
            raise ValueError('missing/ambiguous native Rust asset: ' + platform + '-' + architecture)
        versions.add(matches[0][1])
    if len(versions) != 1:
        raise ValueError('Rust asset versions disagree')
    if any(path.is_symlink() or not path.stat().st_size for path in files):
        raise ValueError('empty/symlink release asset')
    return files


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('directory', type=Path)
    parser.add_argument('manifest', type=Path)
    args = parser.parse_args()
    assets = collect(args.directory)
    args.manifest.write_text(''.join(str(path) + '\n' for path in assets))
    print('Validated nine release assets; unsigned iOS IPA included; evidence excluded.')
