#!/usr/bin/env python3
"""Bounded APK retries for Maven HTTP 429 only; never accept a failed build."""
import argparse
from pathlib import Path
import re
import subprocess
import sys
import time

# Gradle reports the failed URL and HTTP status on the same diagnostic line.
# Do not retry generic build/plugin-resolution errors, 404s, auth, or timeouts.
RATE_LIMIT = re.compile(
    r"Could not (?:GET|HEAD) 'https://(?:repo\.maven\.apache\.org/maven2/|"
    r"repo1\.maven\.org/maven2/|plugins\.gradle\.org/m2/|dl\.google\.com/)[^'\n]+'"
    r"[^\n]*Received status code 429\b", re.IGNORECASE)
BACKOFF_SECONDS = (30, 60)
# cargo ndk builds the Rust bridge for arm64-v8a and x86_64 only (see the
# flutter-android CI job and scripts/local-android-build.sh), and the APK
# audit rejects every other ABI; Flutter's release defaults would otherwise
# package armeabi-v7a engine images the bridge can never serve. These are
# Flutter platform monikers (android-x64 maps to the x86_64 ABI).
TARGET_PLATFORMS = 'android-arm64,android-x64'


def rate_limited(path):
    # Keep memory bounded even when Gradle emits a very large log.
    with path.open('rb') as stream:
        stream.seek(0, 2)
        stream.seek(max(0, stream.tell() - 1024 * 1024))
        return RATE_LIMIT.search(stream.read().decode('utf-8', errors='replace')) is not None


def run_flutter(log):
    define = subprocess.check_output([sys.executable, str(Path(__file__).with_name('flutter-build-version.py'))], text=True).strip()
    with log.open('w') as output:
        process = subprocess.Popen(['flutter', 'build', 'apk', '--release',
                                    '--target-platform', TARGET_PLATFORMS, define],
                                   stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                   text=True, errors='replace')
        try:
            for line in process.stdout:
                output.write(line)
                print(line, end='', flush=True)
            return process.wait()
        finally:
            process.stdout.close()
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()


def build(log_dir, run_attempt=run_flutter, sleep=time.sleep):
    log_dir.mkdir(parents=True, exist_ok=True)
    for attempt in range(len(BACKOFF_SECONDS) + 1):
        log = log_dir / f'apk-attempt-{attempt + 1}.log'
        print(f'Android release build attempt {attempt + 1}/3; log: {log}', flush=True)
        code = run_attempt(log)
        if code == 0:
            return 0
        if attempt == len(BACKOFF_SECONDS) or not rate_limited(log):
            return code if code > 0 else 1
        delay = BACKOFF_SECONDS[attempt]
        print(f'Maven HTTP 429: waiting {delay}s before a fresh Flutter/Gradle invocation', flush=True)
        sleep(delay)
    raise AssertionError('unreachable')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--log-dir', type=Path, required=True)
    args = parser.parse_args()
    sys.exit(build(args.log_dir))
