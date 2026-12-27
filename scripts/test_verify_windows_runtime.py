import importlib.util
import tempfile
import unittest
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / 'scripts' / 'verify-windows-runtime.py'


def load_module():
    spec = importlib.util.spec_from_file_location('verify_windows_runtime', SCRIPT)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class VerifyWindowsRuntimeTests(unittest.TestCase):
    def setUp(self):
        self.module = load_module()
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.root = Path(self.directory.name)

    def write_archive(self, entries):
        archive = self.root / 'bundle.zip'
        with zipfile.ZipFile(archive, 'w') as bundle:
            for entry in entries:
                bundle.writestr(entry, b'x')
        return archive

    def write_list(self, names):
        list_path = self.root / 'runtime.txt'
        list_path.write_text(''.join(f'{name}\n' for name in names), encoding='utf-8')
        return list_path

    def test_entries_with_either_separator_are_recognised(self):
        archive = self.write_archive([
            r'foss-rdp-client\vcruntime140.dll',
            'foss-rdp-client/msvcp140.dll',
            'foss-rdp-client/app.exe',
        ])
        required = self.write_list(['VCRUNTIME140.dll', 'msvcp140.dll'])
        self.assertEqual(self.module.main(['verify', str(archive), str(required)]), 0)

    def test_a_missing_runtime_fails(self):
        archive = self.write_archive(['foss-rdp-client/vcruntime140.dll'])
        required = self.write_list(['concrt140.dll'])
        self.assertEqual(self.module.main(['verify', str(archive), str(required)]), 1)


if __name__ == '__main__':
    unittest.main()
