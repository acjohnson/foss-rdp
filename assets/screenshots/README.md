# Real client screenshots

`scripts/capture-client-screenshots.py` launches the actual Linux release Flutter
binary under Xvfb with software rendering, resizes its native X11 window, and
captures it with ImageMagick. CI uploads the `client-screenshots` artifact.

Reproduce after the normal Linux release build and native-library installation:

```sh
xvfb-run -a -s '-screen 0 1440x1000x24' python3 scripts/capture-client-screenshots.py
```

Requirements: Xvfb, xdotool, ImageMagick, the normal GTK/Flutter Linux runtime.
Images show the connection page at desktop and compact window sizes. The compact
image is a Linux window, **not** an Android/iOS screenshot. No server is contacted,
no private screen is shared, and no remote session or performance is simulated.
Native window captures are not evidence of streaming, mobile or macOS rendering.

## Committed capture provenance

Both PNGs were captured by Linux desktop CI run
[48704940644](https://github.com/acjohnson/foss-rdp/actions/runs/48704940644),
source commit `98b3288`. `connect-desktop.png` is 1200×820;
`connect-compact.png` is 540×820. Both use software-rendered native X11 windows
of the production release app, with no compositing, retouching or synthetic UI.
`provenance.json` records file hashes. The address displayed is the app's default
example value; no server connection is attempted.

A temporary public-pixel annotation relay was used because this workspace could
not download Actions artifacts. It has been removed; normal CI keeps the actual
PNG artifact as the reproducible source of future screenshot refreshes.
