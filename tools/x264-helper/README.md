# Experimental Linux x264 encoder

The server retains OpenH264 as its default. The optional x264 helper runs as
one persistent subprocess per stream; it is not linked into the server or
bundled in standard releases. Its GPL-2.0-or-later source is in this directory.
Build it locally against your distro's libx264 development package (on Debian
or Ubuntu, `libx264-dev`), a C compiler and `pkg-config`:

```sh
cc -O2 tools/x264-helper/main.c -o x264-helper $(pkg-config --cflags --libs x264)
foss-rdp-server --encoder x264 --x264-helper ./x264-helper \
  --encoder-preset ultrafast --fps 60 --max-video-size 1920x1200 --bitrate 7000000
```

Use `superfast` for the other x264 profile. Both use zero lookahead, no B
frames, no frame skipping, and repeated parameter sets on IDRs. Existing
OpenH264 flags are unchanged; its usage, thread, slice and skip switches are
rejected with x264. A missing or failing helper is an error, not a fallback.
Supply only a trusted local executable to `--x264-helper`.

The prepared encoder probe accepts the helper path after the report path.
Its x264 timings include pipe transfer and scheduling, not just libx264
compute. Compare measured bytes and sampled RGB error, not nominal bitrate
alone. No GPU driver or client change is needed.
