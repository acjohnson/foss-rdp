# foss-rdp icons

Original project artwork, licensed under the repository's MIT license.
Deep navy display, mint outline, and a filled, right-facing white arrow (client) or stacked
services (server). Full-bleed square artwork accommodates OS-controlled masks.

Regenerate PNG, Windows ICO, Apple ICNS, and X11 ARGB assets with:

```sh
python3 -m venv .venv
.venv/bin/pip install Pillow
.venv/bin/python scripts/generate-icons.py
```

Builds use committed artwork without downloading an icon generator. Flutter
platform shells are generated in CI; `scripts/apply-app-icons.py` then replaces
launcher resources. Linux additionally requires per-user desktop/icon installation.
The server is a console program: its running taskbar icon belongs to the terminal.
Rust Windows console binaries do not yet embed executable resources. The Flutter
Windows runner embeds the custom ICO; Apple builds use generated asset catalogs.
The CLI viewer sets an X11 window icon; its Wayland app-ID integration remains a
follow-up, so do not assume the Flutter launcher also fixes the native CLI viewer.
