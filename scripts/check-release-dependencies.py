#!/usr/bin/env python3
"""Fail closed on release prerequisites, including PR-only qualification."""
import json
import os

BUILDS = {'qualification-contract', 'rust', 'flutter', 'flutter-android', 'flutter-desktop',
          'macos-linux-release', 'ios-linux-release', 'macos-native-linux', 'linux-arm64'}
QUALIFICATION = 'linux-qualification'


def validate(event, ref, needs):
    if set(needs) != BUILDS | {QUALIFICATION}:
        raise ValueError('unexpected/missing release dependencies')
    if event not in ('push', 'pull_request', 'workflow_dispatch', 'schedule'):
        raise ValueError('unsupported release validation event')
    if event == 'push' and ref != 'refs/heads/main':
        raise ValueError('release push must be main')
    for name, value in needs.items():
        expected = 'skipped' if name == QUALIFICATION and event == 'push' else 'success'
        if value.get('result') != expected:
            raise ValueError(f'{name}: expected {expected}, got {value.get("result")}')


if __name__ == '__main__':
    validate(os.environ['CI_EVENT'], os.environ['CI_REF'], json.loads(os.environ['CI_RESULTS']))
    print('All applicable build and qualification dependencies passed')
