#!/usr/bin/env python3
"""Assert that a Windows archive contains every MSVC runtime DLL it imports.

The bundling step records the DLLs the archive's PE files import; this check
reopens the finished archive, because the archive is what a user runs.

Usage: scripts/verify-windows-runtime.py ARCHIVE LIST
"""

import sys
import zipfile


def main(argv):
    if len(argv) != 3:
        print("usage: verify-windows-runtime.py ARCHIVE LIST", file=sys.stderr)
        return 2
    archive, list_path = argv[1], argv[2]
    try:
        with open(list_path, encoding="utf-8") as handle:
            required = [line.strip() for line in handle if line.strip()]
    except OSError as error:
        print(
            f"::error::cannot read the runtime list {list_path}: {error}; "
            "did the bundling step run?",
            file=sys.stderr,
        )
        return 1
    with zipfile.ZipFile(archive) as bundle:
        # Compress-Archive has used both separators across versions; compare
        # basenames either way so the check reads the archive as written.
        names = {
            entry.filename.replace("\\", "/").rsplit("/", 1)[-1].lower()
            for entry in bundle.infolist()
        }
    missing = [name for name in required if name.lower() not in names]
    if missing:
        print(f"::error::{archive} is missing {', '.join(missing)}", file=sys.stderr)
        return 1
    shipped = ", ".join(required) if required else "none needed"
    print(f"{archive}: MSVC runtime present ({shipped})")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
