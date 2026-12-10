#!/usr/bin/env python3
"""Install a per-user Linux launcher; leave the extracted bundle in place."""
import argparse
import os
from pathlib import Path
import shutil


def quoted(value):
    # Desktop Entry Exec quoting, not shell quoting. Percent is a field code.
    return '"' + str(value).replace('\\', '\\\\').replace('"', '\\"').replace('`', '\\`').replace('$', '\\$').replace('%', '%%') + '"'


def install(executable, role, icons, data_home=None):
    executable = executable.resolve(strict=True)
    if not executable.is_file() or not os.access(executable, os.X_OK):
        raise ValueError("executable must be an executable file")
    if any(c in str(executable) for c in '\n\r'):
        raise ValueError("executable path cannot contain newlines")
    data = Path(data_home or os.environ.get("XDG_DATA_HOME", Path.home() / ".local/share"))
    app_id = "io.github.acjohnson.foss_rdp_" + role
    for size in (16,32,48,64,128,256,512):
        target = data / f"icons/hicolor/{size}x{size}/apps/{app_id}.png"
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(icons / f"foss-rdp-{role}-{size}.png", target)
    desktop = data / f"applications/{app_id}.desktop"
    desktop.parent.mkdir(parents=True, exist_ok=True)
    desktop.write_text(
        "[Desktop Entry]\nType=Application\nVersion=1.0\n"
        f"Name=foss-rdp {role.title()}\nExec={quoted(executable)}\n"
        f"Icon={app_id}\nTerminal={'true' if role == 'server' else 'false'}\n"
        "Categories=Network;RemoteAccess;\n" +
        (f"StartupWMClass={app_id}\n" if role == "client" else ""), encoding="utf-8")
    return desktop


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("executable", type=Path, help="absolute or relative path to the extracted program")
    parser.add_argument("--role", choices=("client","server"), default="client")
    parser.add_argument("--icons", type=Path, default=Path(__file__).resolve().parent / "icons")
    args = parser.parse_args()
    print(install(args.executable, args.role, args.icons))
