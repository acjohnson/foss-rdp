#!/usr/bin/env python3
"""Repair ONLY LFS pointer files erroneously packaged in pinned Darling runtime.

Uses the Swift revision referenced by Darling v0.1.20260608. Git LFS verifies
content hashes; this script independently verifies size/SHA-256 before install.
No Apple SDK is fetched. Run only on a disposable experiment runner.
"""
import argparse
import hashlib
from pathlib import Path
import re
import subprocess

REVISION = '471514f4b4985a604b192e1facac9bbc53dedad3'


def pointer(data):
    match = re.fullmatch(rb'version https://git-lfs.github.com/spec/v1\noid sha256:([0-9a-f]{64})\nsize ([0-9]+)\n', data)
    return (match[1].decode(), int(match[2])) if match else None


def repair(work, runtime):
    work.mkdir(parents=True, exist_ok=True)
    repo = work / 'swift-source'
    # Explicit smudge suppression preserves pointers for the manifest first.
    import os
    env = dict(os.environ, GIT_LFS_SKIP_SMUDGE='1', GIT_TERMINAL_PROMPT='0')
    def git(*args):
        subprocess.run(['git', '-C', str(repo), *args], check=True, timeout=180, env=env)
    subprocess.run(['git', 'init', str(repo)], check=True, timeout=10)
    git('remote', 'add', 'origin', 'https://github.com/darlinghq/darling-swift.git')
    git('fetch', '--depth=1', 'origin', REVISION)
    git('checkout', '--detach', 'FETCH_HEAD')
    # The pinned upstream uses this public LFS endpoint. Do not send GH_TOKEN.
    config = subprocess.check_output(['git', '-C', str(repo), 'config', '-f', '.lfsconfig', '--get', 'lfs.url'], text=True, timeout=10).strip()
    if config != 'https://git-lfs.darlinghq.org/lubos/darling-swift':
        raise RuntimeError('unexpected LFS endpoint in pinned source')
    manifest = {}
    for source in repo.glob('libswift*.dylib'):
        data = source.read_bytes()
        expected = pointer(data)
        destination = runtime / source.name
        if expected and destination.exists() and destination.read_bytes() == data:
            manifest[source.name] = expected
    if not manifest:
        raise RuntimeError('no matching packaged LFS pointers to repair')
    git('lfs', 'install', '--local')
    git('lfs', 'pull', '--include=' + ','.join(sorted(manifest)))
    for name, (digest, size) in manifest.items():
        source = repo / name
        data = source.read_bytes()
        if len(data) != size or hashlib.sha256(data).hexdigest() != digest:
            raise RuntimeError(f'LFS content verification failed for {name}')
        subprocess.run(['sudo', 'install', '-m', '644', str(source), str(runtime / name)], check=True, timeout=10)
        print(f'Restored verified runtime object: {name} sha256={digest} bytes={size}', flush=True)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('work', type=Path)
    parser.add_argument('--runtime', type=Path, default=Path('/usr/libexec/darling/usr/lib/swift'))
    args = parser.parse_args()
    repair(args.work, args.runtime)
