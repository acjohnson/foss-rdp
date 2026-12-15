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

## Record and replay actual remote desktop interaction

Start the usual FOSS RDP server on the machine you want to interact with.
From your **Linux viewer desktop**, run:

```sh
python3 scripts/local-video-replay.py --record 192.168.0.119:4891
```

Approve capture/input on the server if prompted. The normal interactive Rust
viewer opens; its title prompts you to scroll, click or move windows, and play
a video over 30 seconds starting with the first received keyframe. Closing the
viewer early saves a shorter clip if it contains a keyframe. A reconnect ends
the clip instead of splicing two decoder sessions together. The default audio
request is disabled during this diagnostic; it does not record sound or input.

The script runs decode-only, steady-cadence and recorded-arrival playback on
that recording. Steady-cadence playback feeds every received frame at the
server's advertised rate; if fewer frames arrived live it can play faster than
real time. After the report is saved, press Enter to watch the clip again at
its original arrival cadence. Use `--watch-cadence steady` for the final window
at fixed cadence or `--no-watch` to skip it.

**Record only content you are comfortable keeping on disk.** The H.264 clip,
arrival-offset sidecar and timing report are saved in a new private directory
under `baseline-results/local-replay/`. The clip preserves server frame stamps
and may include private desktop content. Nothing is uploaded by the launcher.
Only the recording container uses host networking to connect to the selected
server; playback containers have networking disabled. This diagnostic does
not measure click-to-display latency or physical presentation.
