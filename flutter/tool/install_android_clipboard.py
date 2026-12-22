"""Install the native clipboard adapter into the generated Android shell."""
from pathlib import Path
import re
import xml.etree.ElementTree as ET

root = Path(__file__).resolve().parents[1]
main = root / "android/app/src/main"
(activity,) = main.glob("kotlin/**/MainActivity.kt")
package = re.search(r"^package\s+([\w.]+)", activity.read_text(), re.MULTILINE)
assert package is not None
source = root / "tool/android/MainActivity.kt.in"
activity.write_text(source.read_text().replace("@PACKAGE@", package[1]))
android = "http://schemas.android.com/apk/res/android"
ET.register_namespace("android", android)
manifest = main / "AndroidManifest.xml"
tree = ET.parse(manifest)
app = tree.find("application")
assert app is not None
name = f"{{{android}}}name"
provider = package[1] + ".ClipboardImageProvider"
if not any(child.get(name) == provider for child in app.findall("provider")):
    ET.SubElement(app, "provider", {
        name: provider,
        f"{{{android}}}authorities": "${applicationId}.clipboard",
        f"{{{android}}}exported": "false",
        f"{{{android}}}grantUriPermissions": "true",
    })
    tree.write(manifest, encoding="unicode")
