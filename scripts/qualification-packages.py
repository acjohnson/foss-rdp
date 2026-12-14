#!/usr/bin/env python3
"""Prepare once; verify and install a checksummed APT transaction offline."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess as S

PACKAGES = '''libgtk-3-dev libglu1-mesa libpipewire-0.3-dev libspa-0.2-dev
libxkbcommon-dev python3-tk xvfb xdotool imagemagick x11-xserver-utils
libegl1-mesa-dev libgles2-mesa-dev libwayland-dev'''.split()

PROFILES = {'base': PACKAGES, 'audio-pulse': ['pulseaudio', 'pulseaudio-utils'],
            'audio-pipewire': ['pipewire-pulse', 'wireplumber']}


def baseline():
    return dict(image=os.environ['ImageOS'], version=os.environ['ImageVersion'],
                architecture=S.check_output(['dpkg', '--print-architecture'], text=True).strip(),
                packages=hashlib.sha256(S.check_output(['dpkg-query', '-W', '-f=${Package}=${Version}\\n'])).hexdigest())


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def verify(path, current, profile='base'):
    manifest = json.loads((path/'manifest.json').read_text())
    if manifest['baseline'] != current or manifest['requested'] != PROFILES[profile]:
        raise ValueError('dependency artifact does not match exact runner baseline/package contract')
    files = {p.name:digest(p) for p in path.glob('*.deb')}
    if files != manifest['files']:
        raise ValueError('dependency artifact checksum/file inventory mismatch')
    return manifest


def check_installed(profile='base'):
    for package in PROFILES[profile]:
        status = S.check_output(['dpkg-query', '-W', '-f=${Status}', package], text=True)
        if status != 'install ok installed':
            raise ValueError(f'{package}: {status}')


def apt_install_args(path, files):
    # --no-download also prevents APT from staging a file: argument into its
    # default archive cache. Point it at the already verified archive store.
    return ['apt-get', '--no-download', '--no-install-recommends',
            '-o', f'Dir::Cache::archives={path}', '-y', 'install', *files]


def install(path, profile):
    verify(path, baseline(), profile)
    files = sorted(str(p) for p in path.glob('*.deb'))
    if files:
        # No mirror fallback: dependencies must be in the published artifact.
        S.run(['sudo', 'env', 'DEBIAN_FRONTEND=noninteractive', 'NEEDRESTART_MODE=a',
               'unshare', '--net', *apt_install_args(path, files)], check=True)
    check_installed(profile)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('mode', choices=('prepare', 'install', 'check'))
    parser.add_argument('--profile', choices=PROFILES, default='base')
    parser.add_argument('--path', type=Path, default=Path('qualification-packages'))
    args = parser.parse_args()
    root = args.path.resolve()
    if args.mode == 'check':
        check_installed(args.profile)
        return
    if args.mode == 'prepare':
        S.run(['sudo', 'apt-get', 'update'], check=True)
        # Preserve the original PulseAudio -> PipeWire-Pulse test ordering.
        # These packages can conflict; each offline transaction is resolved
        # against the exact installed state produced by the previous one.
        for profile, packages in PROFILES.items():
            path = root/profile
            path.mkdir(parents=True, exist_ok=True)
            initial = baseline()
            S.run(['sudo', 'apt-get', '--download-only', '--no-install-recommends', '-y',
                   '-o', f'Dir::Cache::archives={path}', 'install', *packages], check=True)
            if baseline() != initial:
                raise ValueError('download unexpectedly changed installed packages')
            manifest = dict(baseline=initial, requested=packages,
                            files={p.name:digest(p) for p in path.glob('*.deb')})
            (path/'manifest.json').write_text(json.dumps(manifest, indent=2)+'\n')
            # Validate offline installation now, not only in benchmark runners.
            install(path, profile)
            # APT creates a private _apt-owned directory. It must be empty on
            # success; remove it so artifact/cache globbing needs no privilege.
            if (path/'partial').exists():
                S.run(['sudo', 'rmdir', str(path/'partial')], check=True)
    else:
        install(root/args.profile, args.profile)
    print(f'Qualification package artifact {args.mode}: verified')


if __name__ == '__main__':
    main()
