# Rust-first software decode / native GL iteration

Flutter renderer work is paused. The portable clients and wire/FFI contracts
remain unchanged. This first reference milestone deliberately isolates codec
output and GL ownership before integrating a new interactive renderer.

## Implemented reference pipeline

* `OpenH264Decoder::decode_yuv` copies visible Y/U/V rows into owned packed
  planes before the next decoder call can invalidate borrowed decoder memory.
  It preserves the timestamp and avoids CPU YUV-to-RGBA conversion. This is
  software decoding and a plane copy, **not zero-copy decoding**.
* A Linux-only, opt-in `native-gl` feature builds an EGL/GLES2 reference renderer.
  One owner creates, uses, and explicitly destroys the context and pbuffer.
  Rust rejects concurrent reference owners; the renderer is neither Send nor
  Sync. It does not borrow a Flutter context. Uploads use persistent textures,
  with a BT.601 limited-range shader, nearest sampling and explicit chroma
  addressing (including odd dimensions).
* `foss-rdp-gl-probe` encodes a changing 1280x720 fixture once, then supplies
  identical access units to separate software decoders. It alternates four
  rounds of RGBA decode/upload/draw and YUV decode/upload/shader draw. Both
  paths complete each frame with `glFinish`; CPU RGBA conversion is included
  only in the RGBA path. Every output is read back and compared to independent
  OpenH264 RGBA output, outside the timed region. Tight maximum-error/MAE gates
  reject stale frames, swapped chroma, wrong range and incorrect output.
* Explicit close and repeated create/destroy, malformed planes, competing
  owners and odd chroma geometry are checked. Decoder tests check ownership
  across reuse/destruction and timestamps. Fixed-size surfaces are recreated
  for geometry changes, not silently resized underneath EGL.

## Reproduce on Linux

Install EGL/GLES development headers plus the normal build prerequisites and
Xvfb. No hardware codec or physical GPU is required:

```sh
cargo build --release -p foss-rdp-client --features native-gl --bin foss-rdp-gl-probe
LIBGL_ALWAYS_SOFTWARE=1 xvfb-run -a target/release/foss-rdp-gl-probe
```

Results are printed as `RUST_GL_REFERENCE` notices and written to
`rust-gl-reference.json` (CI artifact: `rust-gl-reference`). The CI feature
build also gets strict Clippy coverage. Normal/Flutter/Apple/mobile builds do
not acquire EGL linkage from this feature unless explicitly enabled on Linux.

## Measurement boundaries and remaining work

`pipeline_hz` measures software decode plus **completed offscreen upload/draw**.
It excludes encoder fixture construction, reference conversion and pixel
readback. Process CPU includes driver worker threads during the timed region.
It is **not** an interactive window, swap rate, refresh cadence, physical
scanout, network session, or comparison against minifb's existing software
presentation backend. The RGBA GL comparator holds presentation technology
constant to isolate decoder-output/conversion/upload differences.

Next: use the evidence to decide whether to integrate this owner/shader into
an opt-in Rust interactive window, retaining the shared latest-frame,
audio/input/consent/reconnect engine and testing those paths. Then measure live
Rust server/client sessions against the current Rust viewer. Independently
profile server capture/conversion/encoding and count successful emitted/decoded
frames at comparable quality; encode calls or skipped inputs are not delivered
FPS. Existing server measurements already exceed the 8.33 ms budget in the
720p software fixture. Do not force a 120 default or claim a live throughput
improvement from this finite reference experiment.

Flutter integration only resumes after the Rust interactive pipeline has
correct lifetime/resize/reconnect behavior and measured benefit. This reference
milestone alone does not complete that acceptance criterion.

## First software-runner observations

CI 49120150392, revision 7667f50: all reference correctness/lifecycle checks
passed, including odd geometry. Four alternating rounds of 40 identical access
units per path gave the following medians (ratios are not physical FPS):

| Timed endpoint | RGBA + GL | YUV + shader GL |
| --- | ---: | ---: |
| Software decode/output (ms/frame) | 8.316 | 6.854 |
| Completed upload/draw (ms/frame) | 2.360 | 4.241 |
| Combined offscreen throughput (frames/s) | 93.55 | 89.13 |
| Process CPU (ms/frame, including driver workers) | 15.79 | 21.80 |

Maximum YUV-rendered channel error was 1; RGBA readback was exact. Each round
ended with zero live reference contexts. This establishes a working ownership
and shader reference, **not a performance win**. On forced software GL, lower
CPU decode/output time was outweighed by more expensive shader rendering. It
does not establish how a real GPU renderer performs with software decoding.
The earlier basic shader run (49119641266) likewise did not establish a gain.
Do not promote the YUV path to the default on this evidence.

## Downloaded Linux edge client (PR 53)

Linux edge packaging now explicitly includes `native-gl`, with software still
selected by default. Check the downloaded executable's `--help` for compiled
renderer availability; older archives may lack it. Run:

```sh
FOSS_RDP_RUST_RENDERER=gl-yuv ./foss-rdp-client SERVER_IP:4891 --max-fps 90
```

`--features native-gl` is only a **Cargo build** option, not a client runtime
argument. EGL/GLES and a working X11/Wayland session are still required; the
feature does not guarantee hardware acceleration. Packaging validates renderer
availability on the archive's extracted executable. Actual renderer correctness
remains covered by the separate X11/native-Wayland window tests.

## Interactive X11 follow-up (PR 47)

Build `cargo build --release -p foss-rdp-client --features native-gl --bin foss-rdp-client`
and opt in at launch:

```sh
FOSS_RDP_RUST_RENDERER=gl-yuv target/release/foss-rdp-client --host SERVER
# Comparator: native RGBA decode/conversion followed by GL upload/presentation
FOSS_RDP_RUST_RENDERER=gl-rgba target/release/foss-rdp-client --host SERVER
# Unchanged portable default
FOSS_RDP_RUST_RENDERER=software target/release/foss-rdp-client --host SERVER
```

At the PR 47 milestone both GL modes required a Linux **X11** minifb window.
PR 48 adds native Wayland as described below. An unsupported
backend or unavailable/mismatched EGL visual fails explicitly, not silently
into a different benchmark path. On a Wayland desktop XWayland can be selected
with `WAYLAND_DISPLAY=`; native Wayland EGL was not implemented in PR 47 (now added in PR 48).
No GPU codec is used. Normal builds do not require the feature or EGL headers.

The GL window uses the minifb Xlib display/window, chooses an EGL config matching
its actual visual, and owns its own context/surface. It never borrows Flutter
state. All GL access, resize and deletion occur on the UI thread; explicit close
precedes window destruction, including RAII error paths. The framebuffer is
vertically oriented for the window (unlike bottom-up offscreen readback).
Source geometry changes reallocate bounded texture storage; repeat UI ticks
reuse uploaded textures. Surface resizes query current EGL dimensions and
stretch to the full window, matching the existing normalized pointer geometry.
Swap interval zero requests uncapped submissions, **not** physical scanout.

The shared session selects either existing RGBA output or owned YUV output
before decoding. Both traverse the same bounded audio-master scheduler and
latest-wins mailbox logic. Reconnect clearing, terminal errors, close wakeups,
audio, consent and input gating remain common. Flutter continues to select
RGBA and does not enable native GL. The capture, wire and FFI frame layout have
not changed. A reconnect unit fixture runs both output modes through changed
stream dimensions, fresh-decoder colors, safe held-key handling and mute.

CI checks actual GL window pixels across production-server restart and retained
TCP resumption/input, runs the full deterministic keyboard set for both GL
modes through the Forky/Budgie Wayland server, and compares three sequential
live 120-target sessions (`scripts/test-rust-viewer-timing.py`). The comparison
requires asymmetric composited color markers (including window resize), decode
progress, graceful explicit cleanup and zero decode errors. `rust-viewer-evidence`
contains per-mode logs, source reports, actual composition screenshots,
reconnect evidence and timing JSON. These are synthetic software-runner sessions,
not identical-frame A/B, perceptual quality certification or physical 120Hz.

`RUST_VIEWER_TIMING` counts **unique frames consumed by the window loop**, not
repeat swaps. Upload submission timing does not include GPU completion; the
finite fixture remains the completion/reference comparator. Live CPU is sampled
from process counters over a separately identified 15-second interval; whole
loop consumption rates include startup/resize/exit time and are not that exact
CPU interval. The production software renderer remains unchanged, including
its RGBA-to-minifb conversion. No default is switched and no gain is assumed.
Server capture/conversion/encoding optimization remains a separate next step;
this PR does not claim to remove its measured 8.33ms-budget bottleneck.

### First accepted interactive evidence

At e7651dc, CI **49127544546** and Forky **49127544565** passed. Sequential
120-target sessions on software Mesa produced:

| Backend | Unique window-consumed frames/s | Viewer CPU cores | Server CPU cores |
| --- | ---: | ---: | ---: |
| Existing software | 76.14 | 0.410 | 0.995 |
| RGBA + EGL | 73.73 | 0.747 | 0.995 |
| YUV + shader EGL | 71.64 | 1.124 | 0.991 |

Both GL modes rendered all asymmetric markers in the correct orientation,
passed live surface resize, restart and retained-input resumption, and exited
cleanly with renderer destruction before the window. Both passed **119**
deterministic native-keyboard cases through the Wayland server; original
software X11 and Wayland input each retained their 119-case pass.

These observations **do not show a GL throughput/CPU improvement**. They are
sequential animated windows, not identical frames or physical scanout. In this
configuration the existing Rust software path already consumes substantially
more frames than the earlier Flutter texture client-stage endpoint, but those
are different runs/endpoints and not a controlled Rust-vs-Flutter benchmark.
The server used roughly one CPU core across all three windows; its software
capture/encode pipeline remains the next independent profiling target. Do not
switch defaults or resume Flutter GL integration on a claimed performance win.
The tested EGL ownership and interactive integration are retained as opt-in
infrastructure, unlike the rejected leaking Flutter implementation.

## Native Wayland EGL follow-up (PR 48)

The Linux `native-gl` experiment now accepts **native Wayland** window/display
handles as well as X11. `FOSS_RDP_RUST_RENDERER=gl-yuv` (or `gl-rgba`) selects
the same software decoder/output mode as before. Keep `WAYLAND_DISPLAY` set for
native Wayland; no XWayland fallback is needed. The process reports
`RUST_WINDOW_BACKEND wayland` so tests cannot confuse native Wayland with X11.
The portable renderer remains default; Flutter and server encoding are unchanged.

Wayland uses an explicitly selected `EGL_PLATFORM_WAYLAND_EXT` display and an
owned `wl_egl_window` wrapping minifb's real system-backed `wl_surface`. Surface
geometry and decoded texture geometry remain separate: compositor configures
resize `wl_egl_window`, while stream size changes reallocate textures. A narrow
vendored minifb hook acknowledges the newest xdg-shell configure **before**
`eglSwapBuffers` commits it, without pumping input or attaching SHM content.
The GL window is resizable, minifb automatic presentation is disabled, and only
`update()` is used for input dispatch. GL objects/EGL surface/context and native
EGL window are destroyed on the owner thread before minifb's borrowed surface
and display. There is no borrowed Flutter context or new hardware codec.

Forky CI retains software X11/Wayland and X11 GL tests, and adds native Wayland
GL-RGBA and GL-YUV full keyboard cases. Both native GL modes additionally run
on the **actual Budgie 10.10-or-newer session**, with DISPLAY absent, compositor
screenshots, asymmetric orientation markers, fullscreen/unfullscreen configure
and resize, production-server restart and retained TCP/input resumption, fresh
post-reconnect colors and explicit owner-thread cleanup. Pixel-test capture is
on an isolated Xvfb to avoid desktop recursion; the keyboard phase separately
uses the production Wayland capture/input server. Artifacts stay in
`forky-keyboard-evidence` under each native renderer's `budgie-native-gl` folder.
This is automated headless software-Mesa coverage, not hardware/scanout or an
FPS improvement claim.

At 85b3235, Forky **49136843615** passed all six 119-case renderer/input
combinations and both actual Budgie native-GL presentation suites: asymmetric
pixels, configure/resize, production restart, fresh colors after generation two,
retained capture/control resources and explicit close. Main CI validation and
final revision checks are recorded in the PR. Native Wayland builds additionally
require `libwayland-dev` / the Wayland EGL development library; no new dependency
is imposed on default builds. The finite reference Xvfb now uses `-noreset` so
last-client disconnects between EGL lifecycle rounds cannot reset its server.
