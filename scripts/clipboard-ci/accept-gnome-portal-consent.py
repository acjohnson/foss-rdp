#!/usr/bin/python3
"""Click the real GNOME portal dialog in an isolated, disposable CI session."""
import time

import pyatspi


def descendants(root):
    yield root
    for child in root:
        if child is not None:
            yield from descendants(child)


def showing(node):
    return node.getState().contains(pyatspi.STATE_SHOWING)


def main():
    deadline = time.monotonic() + 60
    observed = set()
    while time.monotonic() < deadline:
        try:
            for app in pyatspi.Registry.getDesktop(0):
                if app is None or "portal" not in app.name.lower():
                    continue
                for window in app:
                    if window is None or window.name != "Remote Desktop" or not showing(window):
                        continue
                    nodes = list(descendants(window))
                    observed.update((node.getRoleName(), node.name) for node in nodes)
                    clipboard = any(
                        node.name.replace("_", "") == "Allow Clipboard Access" and showing(node)
                        for node in nodes
                    )
                    if not clipboard:
                        continue
                    for node in nodes:
                        if (
                            node.getRole() == pyatspi.ROLE_PUSH_BUTTON
                            and node.name.replace("_", "") == "Share"
                            and showing(node)
                            and node.getState().contains(pyatspi.STATE_SENSITIVE)
                            and node.queryAction().doAction(0)
                        ):
                            print("Accepted GNOME Remote Desktop's normal Share dialog")
                            return
        except (LookupError, RuntimeError):
            # The accessibility tree may change while the dialog is mapped.
            pass
        time.sleep(0.25)
    raise SystemExit(f"No actionable Remote Desktop clipboard consent dialog: {sorted(observed)}")


if __name__ == "__main__":
    main()
