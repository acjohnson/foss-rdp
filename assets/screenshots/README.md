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
