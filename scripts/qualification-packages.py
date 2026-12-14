#!/usr/bin/env python3
"""Prepare once; verify and install a checksummed APT transaction offline."""
import argparse
import hashlib
import json
import os
import platform
from pathlib import Path
import subprocess as S

PACKAGES = '''libgtk-3-dev libglu1-mesa libpipewire-0.3-dev libspa-0.2-dev
libxkbcommon-dev python3-tk xvfb xdotool imagemagick x11-xserver-utils
libegl1-mesa-dev libgles2-mesa-dev libwayland-dev'''.split()

PROFILES = {'base': PACKAGES, 'audio-pulse': ['pulseaudio', 'pulseaudio-utils'],
            'audio-pipewire': ['pipewire-pulse', 'wireplumber']}


QUALIFICATION_PROFILES = tuple(PROFILES)
LLVM = ['clang-18', 'llvm-18']
CAPTURE = ['libpipewire-0.3-dev', 'libspa-0.2-dev', 'libxkbcommon-dev']
PROFILES.update({
    'linux-desktop': ['libgtk-3-dev', 'libglu1-mesa', *CAPTURE, 'python3-tk',
                      'xvfb', 'xdotool', 'imagemagick', 'x11-xserver-utils'],
    'apple-ios': LLVM,
    'apple-macos-native': [*LLVM, 'lld-18', *CAPTURE],
    'apple-macos-flutter': [*LLVM, 'lld-18', 'libc++-18-dev'],
    'stability-soak': ['xvfb', 'x11-xserver-utils', 'iproute2', 'python3-tk', *CAPTURE],
})


def baseline():
    release = platform.freedesktop_os_release()
    return dict(distribution={key: release[key] for key in ('ID', 'VERSION_ID')},
                image=os.environ['ImageOS'], version=os.environ['ImageVersion'],
                architecture=S.check_output(['dpkg', '--print-architecture'], text=True).strip(),
                packages=hashlib.sha256(S.check_output(['dpkg-query', '-W', '-f=${Package}=${Version}\\n'])).hexdigest())


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def verify(path, current, profile='base', preparing=False):
    manifest = json.loads((path/'manifest.json').read_text())
    recorded = manifest['baseline']
    # Hosted image revisions and unrelated tools can differ across VMs. They
    # are provenance, not the ABI contract. Required package versions and APT's
    # offline dependency solver validate the actual consumer environment.
    for key in ('image', 'architecture', 'distribution'):
        if key not in recorded or key not in current or recorded[key] != current[key]:
            raise ValueError(f'dependency artifact {key} mismatch: prepared={recorded.get(key)!r}; consumer={current.get(key)!r}')
    if manifest['requested'] != PROFILES[profile]:
        raise ValueError(f'dependency artifact package contract mismatch for {profile}')
    if not preparing:
        installed = manifest.get('installed', {})
        if set(installed) != set(PROFILES[profile]) or any(not isinstance(v, str) or not v for v in installed.values()):
            raise ValueError('dependency artifact missing required installed-version contract')
    files = {p.name:digest(p) for p in path.glob('*.deb')}
    if files != manifest['files']:
        raise ValueError('dependency artifact checksum/file inventory mismatch')
    print('Dependency provenance: prepared image revision='+str(recorded.get('version'))+
          '; consumer image revision='+str(current.get('version'))+
          '; identical initial package inventory='+str(recorded.get('packages') == current.get('packages')), flush=True)
    return manifest


def check_installed(profile='base'):
    versions = {}
    for package in PROFILES[profile]:
        output = S.check_output(['dpkg-query', '-W', '-f=${Status}\t${Version}', package], text=True)
        status, version = output.split('\t', 1)
        if status != 'install ok installed':
            raise ValueError(f'{package}: {status}')
        versions[package] = version
    return versions


def recommendations(profile):
    return ['--no-install-recommends'] if profile in QUALIFICATION_PROFILES else ['--install-recommends']


def apt_install_args(path, files, profile='base'):
    # --no-download also prevents APT from staging a file: argument into its
    # default archive cache. Point it at the already verified archive store.
    return ['apt-get', '--no-download', *recommendations(profile),
            '-o', f'Dir::Cache::archives={path}', '-y', 'install', *files]


def install(path, profile, preparing=False):
    manifest = verify(path, baseline(), profile, preparing=preparing)
    files = sorted(str(p) for p in path.glob('*.deb'))
    if files:
        # No mirror fallback: dependencies must be in the published artifact.
        try:
            S.run(['sudo', 'env', 'DEBIAN_FRONTEND=noninteractive', 'NEEDRESTART_MODE=a',
                   'unshare', '--net', *apt_install_args(path, files, profile)], check=True)
        finally:
            # APT recreates this _apt-owned private directory on consumers too.
            # Leaving it in the checkout breaks Flutter's post-job hashFiles.
            if (path/'partial').exists():
                S.run(['sudo', 'rmdir', str(path/'partial')], check=True)
    installed = check_installed(profile)
    if not preparing and installed != manifest['installed']:
        differences = {name: dict(expected=manifest['installed'][name], actual=installed.get(name))
                       for name in PROFILES[profile] if installed.get(name) != manifest['installed'][name]}
        raise ValueError(f'offline installed package version mismatch: {differences}')
    return installed


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('mode', choices=('prepare', 'install', 'check'))
    parser.add_argument('--profile', choices=PROFILES)
    parser.add_argument('--path', type=Path, default=Path('qualification-packages'))
    args = parser.parse_args()
    root = args.path.resolve()
    selected = args.profile or 'base'
    if args.mode == 'check':
        check_installed(selected)
        return
    if args.mode == 'prepare':
        S.run(['sudo', 'apt-get', 'update'], check=True)
        # Preserve the original PulseAudio -> PipeWire-Pulse test ordering.
        # These packages can conflict; each offline transaction is resolved
        # against the exact installed state produced by the previous one.
        profiles = (args.profile,) if args.profile else QUALIFICATION_PROFILES
        for profile in profiles:
            packages = PROFILES[profile]
            path = root/profile
            path.mkdir(parents=True, exist_ok=True)
            initial = baseline()
            S.run(['sudo', 'apt-get', '--download-only', *recommendations(profile), '-y',
                   '-o', f'Dir::Cache::archives={path}', 'install', *packages], check=True)
            if baseline() != initial:
                raise ValueError('download unexpectedly changed installed packages')
            manifest = dict(baseline=initial, requested=packages,
                            files={p.name:digest(p) for p in path.glob('*.deb')})
            (path/'manifest.json').write_text(json.dumps(manifest, indent=2)+'\n')
            # Validate offline installation now, not only in benchmark runners.
            manifest['installed'] = install(path, profile, preparing=True)
            (path/'manifest.json').write_text(json.dumps(manifest, indent=2)+'\n')
            # APT creates a private _apt-owned directory. It must be empty on
            # success; remove it so artifact/cache globbing needs no privilege.
            if (path/'partial').exists():
                S.run(['sudo', 'rmdir', str(path/'partial')], check=True)
    else:
        install(root/selected, selected)
    print(f'APT package artifact {args.mode}: verified')


if __name__ == '__main__':
    main()
