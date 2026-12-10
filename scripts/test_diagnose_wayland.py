import contextlib
import importlib.util
import io
import os
from pathlib import Path
import subprocess
import unittest
from unittest.mock import patch


spec = importlib.util.spec_from_file_location(
    "diagnose_wayland", Path(__file__).with_name("diagnose-wayland.py")
)
diagnostic = importlib.util.module_from_spec(spec)
spec.loader.exec_module(diagnostic)


class RegistryTests(unittest.TestCase):
    def test_parses_registry_without_output_details(self):
        text = """interface: 'wl_output', version: 4, name: 31
        name: 'Private monitor name'
interface: 'wl_seat', version: 8, name: 5
interface: 'zwp_virtual_keyboard_manager_v1', version: 1, name: 17
interface: 'zwlr_virtual_pointer_manager_v1', version: 2, name: 18
interface: 'zxdg_output_manager_v1', version: 3, name: 8
"""
        found = diagnostic.parse_registry(text)
        self.assertEqual(found["wl_output"], [4])
        self.assertEqual(found["wl_seat"], [8])
        self.assertEqual(found["zwp_virtual_keyboard_manager_v1"], [1])
        self.assertEqual(found["zwlr_virtual_pointer_manager_v1"], [2])
        self.assertEqual(found["zxdg_output_manager_v1"], [3])
        self.assertNotIn("Private monitor name", repr(found))

    def test_multiple_and_missing_globals(self):
        found = diagnostic.parse_registry(
            'interface: "wl_seat", version: 9, name: 1\n'
            "interface: 'wl_output', version: 3, name: 2\n"
            "interface: 'wl_output', version: 4, name: 3\n"
        )
        self.assertEqual(found["wl_output"], [3, 4])
        self.assertEqual(found["zwp_virtual_keyboard_manager_v1"], [])

    def test_failed_or_unrecognized_is_not_an_absent_global(self):
        self.assertIsNone(diagnostic.parse_registry("permission denied"))
        self.assertIsNone(diagnostic.parse_registry(""))
        with patch.object(diagnostic.subprocess, "run", side_effect=subprocess.TimeoutExpired("wayland-info", 5)):
            self.assertIsNone(diagnostic.run_limited(["wayland-info"]))

    def test_invalid_portal_xml_is_unknown_not_absent(self):
        self.assertIsNone(diagnostic.remote_desktop_interface("not xml"))
        self.assertIsNone(diagnostic.remote_desktop_interface("<unexpected />"))
        self.assertFalse(diagnostic.remote_desktop_interface("<node/>"))
        self.assertTrue(diagnostic.remote_desktop_interface(
            "<node><interface name='org.freedesktop.portal.RemoteDesktop'/></node>"
        ))

    def test_sanitizes_session_type(self):
        self.assertEqual(diagnostic.session_type("WAYLAND"), "wayland")
        self.assertEqual(diagnostic.session_type("wayland\nPrivate"), "other or unset")

    def test_report_does_not_print_raw_data(self):
        output = """interface: 'wl_output', version: 4, name: 23
interface: 'wl_seat', version: 9, name: 1
    name: 'Secret connector'
"""
        xml = '<node><interface name="org.freedesktop.portal.RemoteDesktop"/></node>'
        captured = io.StringIO()
        with patch.dict(os.environ, {"XDG_SESSION_TYPE": "wayland", "WAYLAND_DISPLAY": "secret-display"}, clear=True), patch.object(
            diagnostic.shutil, "which", return_value="/installed"
        ), patch.object(diagnostic, "run_limited", side_effect=[output, xml]), contextlib.redirect_stdout(captured):
            self.assertEqual(diagnostic.main(), 0)
        report = captured.getvalue()
        self.assertIn("Session type: wayland", report)
        self.assertIn("Outputs: 1 advertised", report)
        self.assertIn("Virtual keyboard: not advertised", report)
        self.assertIn("RemoteDesktop frontend interface: advertised", report)
        self.assertNotIn("Secret connector", report)
        self.assertNotIn("secret-display", report)
        self.assertNotIn("name: 23", report)

    def test_unknown_query_is_not_reported_as_unsupported(self):
        captured = io.StringIO()
        with patch.dict(os.environ, {}, clear=True), patch.object(
            diagnostic.shutil, "which", return_value="/installed"
        ), patch.object(diagnostic, "run_limited", return_value=None), contextlib.redirect_stdout(captured):
            diagnostic.main()
        self.assertIn("Wayland registry: unknown", captured.getvalue())
        self.assertNotIn("Virtual keyboard: not advertised", captured.getvalue())

    def test_wayland_socket_is_not_consumed(self):
        captured = io.StringIO()
        with patch.dict(os.environ, {"WAYLAND_SOCKET": "3"}, clear=True), patch.object(
            diagnostic.shutil, "which", side_effect=lambda name: "/installed" if name == "wayland-info" else None
        ), patch.object(diagnostic, "run_limited") as run, contextlib.redirect_stdout(captured):
            diagnostic.main()
        self.assertIn("Wayland registry: unknown (WAYLAND_SOCKET is set)", captured.getvalue())
        run.assert_not_called()


if __name__ == "__main__":
    unittest.main()
