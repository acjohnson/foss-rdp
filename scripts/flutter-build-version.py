#!/usr/bin/env python3
"""Emit a single Dart define for a release built from this checkout."""
from pathlib import Path
import re
import subprocess

ROOT = Path(__file__).resolve().parent.parent


def build_define():
    version = re.search(r'^version:[ \t]*(\S+)[ \t]*$',
                        (ROOT / 'flutter/pubspec.yaml').read_text(), re.MULTILINE)
    if not version:
        raise ValueError('Missing Flutter package version')
    sha = subprocess.check_output(['git', 'rev-parse', '--verify', 'HEAD'], cwd=ROOT, text=True).strip()
    if not re.fullmatch(r'[0-9a-f]{40}|[0-9a-f]{64}', sha):
        raise ValueError('Invalid checkout commit')
    return f'--dart-define=FOSS_RDP_BUILD_VERSION={version[1]} ({sha[:12]})'


if __name__ == '__main__':
    print(build_define())
