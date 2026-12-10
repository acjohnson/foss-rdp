#!/usr/bin/env python3
"""Apply committed icons after flutter create; fail on missing platform shells."""
import argparse
import json
from pathlib import Path
import re
import shutil

ROOT = Path(__file__).resolve().parents[1]
ICONS = ROOT / "assets/icons"
APP_ID = "io.github.acjohnson.foss_rdp_client"


def copy(size, target):
    target.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(ICONS / f"foss-rdp-client-{size}.png", target)


def apply(platform, root=ROOT / "flutter"):
    shell = root / platform
    if not shell.is_dir():
        raise RuntimeError(f"generate Flutter {platform} shell first")
    if platform == "linux":
        cmake = shell / "CMakeLists.txt"
        text, count = re.subn(r'set\(APPLICATION_ID "[^"]+"\)', f'set(APPLICATION_ID "{APP_ID}")', cmake.read_text())
        if count != 1:
            raise RuntimeError("Linux APPLICATION_ID template changed")
        cmake.write_text(text)
        runner = shell / "runner/my_application.cc"
        text = runner.read_text()
        anchor = "  gtk_window_set_default_size(window, 1280, 720);"
        if anchor not in text:
            raise RuntimeError("Linux window initialization template changed")
        addition = '\n  gtk_window_set_icon_name(window, "' + APP_ID + '");'
        if addition not in text:
            text = text.replace(anchor, anchor + addition)
        runner.write_text(text)
    elif platform == "windows":
        shutil.copyfile(ICONS / "foss-rdp-client.ico", shell / "runner/resources/app_icon.ico")
    elif platform == "android":
        res = shell / "app/src/main/res"
        for density, size in (("mdpi",48),("hdpi",72),("xhdpi",96),("xxhdpi",144),("xxxhdpi",192)):
            copy(size, res / f"mipmap-{density}/ic_launcher.png")
    elif platform in ("ios", "macos"):
        catalog = shell / ("Runner/Assets.xcassets/AppIcon.appiconset" if platform == "ios" else "Runner/Assets.xcassets/AppIcon.appiconset")
        contents = json.loads((catalog / "Contents.json").read_text())
        for entry in contents["images"]:
            if "filename" in entry:
                # Existing names are retained. Xcode handles scaling; use the
                # exact dimensions declared by each catalog entry.
                size = round(float(entry["size"].split("x")[0]) * float(entry.get("scale", "1x")[:-1]))
                copy(size, catalog / entry["filename"])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("platform", choices=("linux","windows","android","ios","macos"))
    apply(parser.parse_args().platform)
