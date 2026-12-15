# Local H.264 replay smoke test

On the **Linux viewer machine**, from this repository, run:

```sh
python3 scripts/local-video-replay.py
```

You need Python 3 and access to a **local Docker daemon**. Rust, Cargo,
libx264, and graphics build dependencies are installed inside Docker, not on
your host. The first run builds the image; later builds reuse Docker's cache.
No running server or GPU driver installation is required for the test.

The script generates 1920×1200 fixtures, then runs the same OpenH264 Fast and
x264 Ultrafast access units through the Rust viewer in two modes: unpaced
decode-only and paced render submission at 60 fps. It prints the
`RUST_REPLAY_TIMING` lines and saves labeled rows to
`baseline-results/local-replay/replay-results.json`, with the encoder report
and fixtures alongside it.

By default it opens the GL YUV viewer on your Wayland or authenticated X11
desktop. It passes accessible DRM render nodes to the viewer container but
Mesa may still use software rendering, depending on the host GPU and driver.
Replay containers run without network access. To test a different renderer or
run a smoke test without a display:

```sh
python3 scripts/local-video-replay.py --renderer software
python3 scripts/local-video-replay.py --fixture moving-color-tiles
python3 scripts/local-video-replay.py --headless
```

Use the desktop run when diagnosing choppiness on your viewer. `--headless`
uses Xvfb in the container, not your desktop compositor. Both modes measure
serial decode/render and deadline misses, not physical scanout, audio sync,
or the live TCP and mailbox path. Disk I/O is outside the replay timer.
