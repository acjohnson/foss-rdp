#!/usr/bin/env python3
"""Read-only local diagnostics for Wayland remote-control support.

Does not create input devices, capture screens, request permission, or send
results anywhere. Run inside the graphical session, without sudo.
"""

import os
import re
import shutil
import subprocess
import sys
import xml.etree.ElementTree as ET

# wayland-info prints one line per registry global, followed by object details.
# Ignore all details so connector names, screen data and arbitrary environment
# values do not make their way into the report.
GLOBAL = re.compile(
    r"^\s*interface:\s*['\"]([^'\"]+)['\"]\s*,\s*version:\s*(\d{1,10})(?:\s*,|\s*$)"
)
INTERFACES = {
    "wl_seat": "Seats",
    "wl_output": "Outputs",
    "zwp_virtual_keyboard_manager_v1": "Virtual keyboard",
    "zwlr_virtual_pointer_manager_v1": "Virtual pointer",
    "zxdg_output_manager_v1": "Logical output manager",
}


def parse_registry(text):
    """Return versions of selected globals; None means output was unrecognized."""
    interfaces = {name: [] for name in INTERFACES}
    saw_global = False
    for line in text.splitlines():
        match = GLOBAL.match(line)
        if not match:
            continue
        saw_global = True
        interface, version = match.groups()
        if interface in interfaces:
            interfaces[interface].append(int(version))
    return interfaces if saw_global else None


def run_limited(args):
    """Run a local diagnostic command without leaking its stderr into output."""
    try:
        result = subprocess.run(
            args,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            timeout=5,
            check=False,
            text=True,
            errors="replace",
            env={**os.environ, "LC_ALL": "C"},
        )
    except (OSError, subprocess.TimeoutExpired):
        return None
    return result.stdout if result.returncode == 0 else None


def remote_desktop_interface(xml):
    """Return None for invalid responses, not a false negative."""
    try:
        node = ET.fromstring(xml)
    except ET.ParseError:
        return None
    if node.tag != "node":
        return None
    return any(
        item.get("name") == "org.freedesktop.portal.RemoteDesktop"
        for item in node.iter("interface")
    )


def session_type(value):
    value = value.lower()
    if value in ("wayland", "x11", "tty"):
        return value
    return "other or unset"


def main():
    print("foss-rdp Wayland diagnostic (read-only)")
    print("No input is injected, no screen is captured, and no report is uploaded.")
    print("Review this report before sharing it.")
    print()
    print(f"Session type: {session_type(os.environ.get('XDG_SESSION_TYPE', ''))}")
    print("WAYLAND_DISPLAY: " + ("set" if os.environ.get("WAYLAND_DISPLAY") else "not set"))
    print("WAYLAND_SOCKET: " + ("set" if os.environ.get("WAYLAND_SOCKET") else "not set"))
    print("Local approval helper (zenity): " + ("available" if shutil.which("zenity") else "not found"))
    print()

    if not shutil.which("wayland-info"):
        print("Wayland registry: unknown (wayland-info is not installed)")
        print("Install the wayland-utils package and run this again for protocol details.")
    elif os.environ.get("WAYLAND_SOCKET"):
        # Some programs take ownership of this fd. Avoid consuming a shared fd
        # or producing a misleading result in this unusual launch environment.
        print("Wayland registry: unknown (WAYLAND_SOCKET is set)")
    else:
        output = run_limited(["wayland-info"])
        registry = parse_registry(output) if output is not None else None
        if registry is None:
            print("Wayland registry: unknown (query failed, timed out, or output was unrecognized)")
        else:
            print("Wayland registry: queried")
            for name, label in INTERFACES.items():
                versions = registry[name]
                if versions:
                    print(f"{label}: {len(versions)} advertised; max version {max(versions)}")
                else:
                    print(f"{label}: not advertised")
    print()

    if not shutil.which("gdbus"):
        print("Portal frontend: unknown (gdbus is not installed)")
    else:
        xml = run_limited([
            "gdbus", "introspect", "--session", "--xml",
            "--dest", "org.freedesktop.portal.Desktop",
            "--object-path", "/org/freedesktop/portal/desktop",
        ])
        present = remote_desktop_interface(xml) if xml is not None else None
        if present is None:
            print("Portal frontend: unknown (query failed, timed out, or output was unrecognized)")
        elif present:
            print("RemoteDesktop frontend interface: advertised")
        else:
            print("RemoteDesktop frontend interface: not advertised by introspection")
        print("Frontend introspection does not prove that an implementation or permission is available.")

    print()
    print("Protocol advertisement alone does not grant control or prove that input will work.")
    print("The foss-rdp server is unauthenticated and unencrypted: use a trusted network or secure tunnel.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
