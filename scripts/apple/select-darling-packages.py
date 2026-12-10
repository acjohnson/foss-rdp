#!/usr/bin/env python3
"""Select pinned Darling CLI deb dependency closure; apt resolves host libraries."""
from pathlib import Path
import re
import subprocess
import sys


def select(directory):
    packages = {}
    for path in sorted(Path(directory).rglob('*.deb')):
        name = subprocess.check_output(['dpkg-deb', '-f', str(path), 'Package'], text=True).strip()
        if name in packages:
            raise RuntimeError(f'duplicate package {name}')
        deps = subprocess.check_output(['dpkg-deb', '-f', str(path), 'Depends'], text=True)
        packages[name] = (path.resolve(), deps)
    if 'darling-cli' not in packages:
        raise RuntimeError('archive contains no darling-cli package')
    selected = set()
    pending = ['darling-cli']
    while pending:
        name = pending.pop()
        if name in selected:
            continue
        selected.add(name)
        for group in packages[name][1].split(','):
            alternatives = re.findall(r'(?:^|\|)\s*([a-z0-9][a-z0-9+.-]*)', group)
            local = next((dep for dep in alternatives if dep in packages), None)
            if local:
                pending.append(local)
    return [str(packages[name][0]) for name in sorted(selected)]


if __name__ == '__main__':
    print('\n'.join(select(sys.argv[1])))
