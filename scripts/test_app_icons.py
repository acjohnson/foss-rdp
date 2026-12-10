import importlib.util
from pathlib import Path
import tempfile
import unittest


def load(name):
    spec = importlib.util.spec_from_file_location(name, Path(__file__).with_name(name + '.py'))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


icons = load('apply-app-icons')
launcher = load('install-linux-launcher')


class IconTests(unittest.TestCase):
    def test_linux_identity_and_idempotence(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / 'linux/runner').mkdir(parents=True)
            cmake = root / 'linux/CMakeLists.txt'
            runner = root / 'linux/runner/my_application.cc'
            cmake.write_text('set(APPLICATION_ID "com.example.app")')
            runner.write_text('  gtk_window_set_default_size(window, 1280, 720);')
            icons.apply('linux', root)
            icons.apply('linux', root)
            self.assertIn(icons.APP_ID, cmake.read_text())
            self.assertEqual(runner.read_text().count('gtk_window_set_icon_name'), 1)

    def test_template_changes_fail(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / 'linux').mkdir()
            (root / 'linux/CMakeLists.txt').write_text('unexpected')
            with self.assertRaises(RuntimeError):
                icons.apply('linux', root)

    def test_launcher_installs_icons_and_quotes_exec(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            exe = root / 'client % with spaces'
            exe.write_text('test')
            exe.chmod(0o755)
            desktop = launcher.install(exe, 'client', icons.ICONS, root / 'data')
            text = desktop.read_text()
            self.assertIn('%% with spaces"', text)
            self.assertIn('Icon=' + icons.APP_ID, text)
            self.assertIn('Terminal=false', text)
            self.assertTrue((root / 'data/icons/hicolor/128x128/apps' / (icons.APP_ID + '.png')).is_file())

    def test_committed_cross_platform_resources(self):
        for suffix in ('ico', 'icns'):
            self.assertGreater((icons.ICONS / ('foss-rdp-client.' + suffix)).stat().st_size, 100)
        for size in (20,29,40,58,60,76,80,87,120,152,167,180,1024):
            self.assertTrue((icons.ICONS / f'foss-rdp-client-{size}.png').is_file())


if __name__ == '__main__':
    unittest.main()
