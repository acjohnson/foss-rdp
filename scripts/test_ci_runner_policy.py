"""Conservative, dependency-free guard for our supported runner syntax.

Workflows may use literal Ubuntu/Windows labels or matrix.os with inline literal
OS lists. Reject other forms rather than silently approving an unknown host.
This is a runner policy check, not a general-purpose YAML parser.
"""
from pathlib import Path
import re
import unittest

ROOT = Path(__file__).resolve().parents[1]
HOST = re.compile(r'(ubuntu|windows)-[A-Za-z0-9_.-]+\Z')


def runner_errors(text):
    # Resolve the supported OS matrix separately for each job, not across
    # unrelated jobs whose safe list could otherwise hide a dynamic matrix.
    jobs = re.search(r'(?m)^jobs:\s*$', text)
    if jobs:
        blocks = re.split(r'(?m)(?=^  [A-Za-z0-9_-]+:)', text[jobs.end():])
        return [error for block in blocks for error in runner_errors(block)]
    errors = []
    matrix_runner = False
    matrix_lists = []
    for number, line in enumerate(text.splitlines(), 1):
        content = line.split('#', 1)[0].strip()
        if not content:
            continue
        runner = re.match(r'^runs-on:\s*(.*)$', content)
        if runner:
            value = runner.group(1).strip().strip('\"\'')
            if re.fullmatch(r'\$\{\{\s*matrix\.os\s*\}\}', value):
                matrix_runner = True
            elif not HOST.fullmatch(value):
                errors.append(f'line {number}: disallowed/unknown runner {value!r}')
        elif 'runs-on' in content:
            errors.append(f'line {number}: unsupported runner declaration')
        os_list = re.match(r'''^(?:-\s*)?["']?os["']?:\s*(.*)$''', content)
        if os_list:
            value = os_list.group(1).strip()
            if not (value.startswith('[') and value.endswith(']')):
                errors.append(f'line {number}: OS matrices must use inline literal lists')
                continue
            hosts = [part.strip().strip('\"\'') for part in value[1:-1].split(',')]
            matrix_lists.append(hosts)
            if not hosts or any(not HOST.fullmatch(host) for host in hosts):
                errors.append(f'line {number}: OS matrix contains a disallowed/unknown host')
        # Reusable job workflows must be local so this scan covers their hosts.
        if re.match(r'^    uses:', line):
            target = line.split('uses:', 1)[1].strip()
            if not target.startswith('./.github/workflows/'):
                errors.append(f'line {number}: unaudited reusable workflow host policy')
    if matrix_runner and not matrix_lists:
        errors.append('matrix.os runner has no auditable literal OS list')
    return errors


class RunnerPolicy(unittest.TestCase):
    def test_all_repository_workflows_use_only_linux_or_windows_hosts(self):
        workflows = sorted((ROOT / '.github/workflows').glob('*.y*ml'))
        self.assertTrue(workflows)
        for path in workflows:
            with self.subTest(workflow=path.name):
                self.assertEqual(runner_errors(path.read_text()), [])

    def test_rejects_native_apple_and_unknown_runner_forms(self):
        for runner in ['macos-latest', 'macos-15-intel', '[self-hosted, macOS]',
                       '${{ inputs.runner }}', '*host', '']:
            with self.subTest(runner=runner):
                self.assertTrue(runner_errors('runs-on: ' + runner))
        self.assertTrue(runner_errors('job: { runs-on: macos-latest }'))
        self.assertTrue(runner_errors('runs-on: ${{ matrix.os }}'))
        self.assertTrue(runner_errors('runs-on: ${{ matrix.os }}\n  os: [ubuntu-latest, macos-latest]'))
        self.assertTrue(runner_errors('    uses: other/repo/.github/workflows/build.yml@main'))

    def test_other_job_cannot_supply_a_safe_matrix_for_an_unknown_host(self):
        self.assertTrue(runner_errors('jobs:\n  safe:\n    runs-on: ${{ matrix.os }}\n'
            '    strategy:\n      matrix:\n        os: [ubuntu-latest]\n'
            '  unknown:\n    runs-on: ${{ matrix.os }}\n    strategy:\n      matrix: ${{ inputs.matrix }}\n'))

    def test_nine_asset_publication_includes_native_macos_ios_arm64_linux_excludes_evidence(self):
        ci = (ROOT / '.github/workflows/ci.yml').read_text()
        self.assertIn('test "${#assets[@]}" -eq 9', ci)
        self.assertIn('foss-rdp-flutter-ios-unsigned.ipa', ci)
        self.assertIn('python3 scripts/collect-release-assets.py dist /tmp/release-assets.txt', ci)
        self.assertIn('needs: [release-layout]', ci)
        self.assertIn('name: Release inventory (dry-run, native macOS and unsigned iOS IPA)', ci)
        self.assertIn('flutter-desktop, macos-linux-release, ios-linux-release, macos-native-linux, linux-arm64]', ci)
        self.assertIn("'foss-rdp-*-linux-aarch64.tar.gz'", ci)
        self.assertIn('uses: ./.github/workflows/ios-linux-release.yml', ci)
        self.assertNotIn('name: Build iOS app', ci)
        self.assertNotIn('name: Upload macOS Rust binaries', ci)
        self.assertIn('gh release delete-asset edge "$obsolete" --yes', ci)
        self.assertIn('foss-rdp-flutter-ios-unsigned.zip)', ci)
        self.assertNotIn('foss-rdp-flutter-ios-unsigned.zip|foss-rdp-*-macos-arm64.tar.gz)', ci)
        self.assertIn('uses: ./.github/workflows/macos-native-linux.yml', ci)

    def test_accepts_linux_hosted_apple_build_names_not_apple_hosts(self):
        self.assertEqual(runner_errors('name: macOS cross-build\nruns-on: ubuntu-24.04'), [])
        self.assertEqual(runner_errors('runs-on: ${{ matrix.os }}\n  os: [ubuntu-latest, windows-latest]'), [])
