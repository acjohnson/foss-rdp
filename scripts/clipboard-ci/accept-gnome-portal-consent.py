#!/usr/bin/python3
"""Click the real GNOME portal dialog in an isolated, disposable CI session."""
import sys
import time

import pyatspi

# Stay short of the caller's `timeout` so this script reports its own verdict
# instead of dying on SIGTERM with no explanation in the log.
DEADLINE_SECONDS = 45


def descendants(root):
    yield root
    for child in root:
        if child is not None:
            yield from descendants(child)


def showing(node):
    return node.getState().contains(pyatspi.STATE_SHOWING)


def dialog_nodes():
    """Yield the nodes of every mapped portal Remote Desktop dialog."""
    for app in pyatspi.Registry.getDesktop(0):
        if app is None or "portal" not in app.name.lower():
            continue
        for window in app:
            if window is None or window.name != "Remote Desktop" or not showing(window):
                continue
            yield list(descendants(window))


def main(argv):
    # A second portal phase in the same session inherits the consent the first
    # phase recorded, so the portal opens no dialog at all. --if-present reads
    # that silence as "already granted"; the phase's own test still fails if
    # the portal never granted clipboard access. Without the flag a missing
    # dialog is a failure, which is the whole point of the first phase.
    if_present = "--if-present" in argv
    deadline = time.monotonic() + DEADLINE_SECONDS
    observed = set()
    presented = False
    print(
        f"Waiting up to {DEADLINE_SECONDS}s for the GNOME Remote Desktop consent dialog",
        flush=True,
    )
    while time.monotonic() < deadline:
        try:
            for nodes in dialog_nodes():
                presented = True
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
                        print("Accepted GNOME Remote Desktop's normal Share dialog", flush=True)
                        return
        except (LookupError, RuntimeError):
            # The accessibility tree may change while the dialog is mapped.
            pass
        time.sleep(0.25)
    if if_present and not presented:
        print(
            "No consent dialog appeared: this session already holds the clipboard grant",
            flush=True,
        )
        return
    raise SystemExit(f"No actionable Remote Desktop clipboard consent dialog: {sorted(observed)}")


if __name__ == "__main__":
    main(sys.argv[1:])
