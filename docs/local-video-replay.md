# Local H.264 replay smoke test

Generate matched 1920×1200 fixtures without a capture session. The encoder
probe reports timed encode calls, output bytes and decoded quality. Fixture
writes and validation happen outside the timed encode calls.

```sh
FOSS_RDP_REPLAY_DIR=./replay cargo run --release -p foss-rdp-server \
  --example prepared_encoder_probe -- encoder-report.json ./x264-helper
```

Omit the helper argument to generate only OpenH264 fixtures. Copy the `.frdp`
files to the Rust viewer machine. Use the same renderer choice for both passes:

```sh
export FOSS_RDP_RUST_RENDERER=gl-yuv  # Linux GL-enabled client; or software/gl-rgba
foss-rdp-client --replay replay/scroll-text-ultrafast.frdp --replay-decode-only
foss-rdp-client --replay replay/scroll-text-ultrafast.frdp
```

The first pass runs the viewer's decoder without pacing, disk I/O, or a window.
The second schedules one access unit per fixed source interval, decodes it,
and submits it through the real software or EGL renderer. It processes every
frame in order and reports missed submission deadlines and start lag instead
of rebasing deadlines or dropping frames. `RUST_REPLAY_TIMING` separates IDR
and delta decode time and render submission. The `gl-yuv` setting uses the
viewer’s planar decode output in both passes.

This is a short **serial decode/render** probe, not a simulation of the live
client's overlapping network/decoder thread and latest-frame mailbox. It
measures submissions, not display scanout. CI checks both passes for OpenH264
and x264 without asserting host-dependent timing thresholds. On a given
viewer, fast decode plus missed deadlines only when rendering points to the
additional rendering/scheduling cost; it does not by itself identify GPU
execution time or prove the live viewer drops frames.
