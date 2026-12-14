# Wayland initial pixel geometry

## Failure

A reported server session advertised 1920x1200 from portal source metadata, then
received its first PipeWire buffer at 3840x2400. The stream loop correctly refuses
unexpected geometry changes, but incorrectly treated this initial logical-versus-
pixel negotiation as a mid-stream resize. Both Flutter and Rust disconnected
before any video was encoded. Encoder flags and client rendering do not control
this initialization ordering.

## Fix

`open_capture` now waits for and validates an actual PipeWire frame before exposing
the capture object to server setup. Its dimensions are therefore buffer pixels
before `StreamStarted` is constructed. The latest frame remains in the shared slot,
so a static desktop does not need another damage notification to supply its first
encoded keyframe. Initialization uses the existing bounded first-frame wait;
failure drops the capture owner, stopping its worker and closing the portal.

Portal monitor metadata is unchanged: source position, logical size and mapping
ID continue to identify the authorized output and input coordinate space. Do not
replace those values with buffer pixel dimensions or assume every compositor's
metadata uses the same units.

The production server's later geometry-change/revocation checks are **unchanged**.
A genuine resize or permission loss must still stop streaming/cancel input and
require fresh authorization. This is not general dynamic-resolution support.

## Regression coverage

- Unit contract: logical 1920x1200 versus buffer 3840x2400, matching dimensions,
  and missing initial source-size metadata resolve from validated frame pixels.
- Invalid first-frame geometry and permission loss still fail initialization.
- Existing stream-loop tests continue to assert geometry/revocation cancellation,
  capture drop, and refusal to encode changed/unauthorized pixels, online/offline.
- The real headless ScreenCast test asserts advertised capture dimensions equal
  actual PipeWire frame dimensions.
- Server lifecycle test asserts `StreamStarted` dimensions equal the decoded first
  keyframe, including independent first keyframes on repeated starts.
- Headless Sway tests retain the original 1x controls and additionally set scale
  2, verify compositor scale, expect 1280x720 buffer pixels, and rerun real portal
  capture plus server lifecycle before restoring scale 1 for input controls.

These tests exercise the supported headless portal backend; a successful run is
not a claim of runtime coverage on every GNOME/KDE portal version. The reported
real scaled desktop should be retested with the resulting server binary.

## Validation status

Local Python suite: 184 tests pass. Rust sources formatted and shell syntax checked.
Native build/unit tests, scaled headless capture, server lifecycle and the full
qualification suite require CI validation; do not label the fix runtime-validated
before those results are available. Previous docs-only CI success was at an earlier
head and does not validate this production change.

## Initial full-CI infrastructure failure

At head `b58d7ec`, Linux native format/Clippy/tests and the normal/scaled headless
Wayland controls passed. Full qualification was blocked by the encoder-tuning
runner's **package setup**, not an encoder measurement: its install step ran from
15:58:30 to 16:18:37 UTC until the 20-minute job deadline cancelled it. The selected
q_14 audit never started; the execution ledger correctly rejected its skipped
outcome. No evidence from that run establishes a package-manager root cause beyond
the observed setup stall.

Qualification setup now uses hard external deadlines (60s update, 120s install,
10s termination grace each), bounded 15s network operations, no automatic network
retries, a 30s dpkg-lock wait, and a four-minute step safeguard. Graphics dependencies
are included in that bounded setup rather than a separate bootstrap download.
Failures retain log context as annotations and remain fatal. The 20-minute job
ceiling is not raised, benchmarks are not shortened, and the result gate reports
upstream failed/cancelled step IDs when selected steps were skipped.

Local regression tests simulate update/install timeouts and verify propagation,
no hidden retries, deadline options, and setup-cancellation diagnostic context.
Fresh full CI is still required; the earlier native success does not make the
cancelled qualification matrix a passing run.

### Package-footprint follow-up

The 120s install bound exposed another issue: some qualification runners were
still downloading a transaction with 33 upgrades and 144 new packages (66.5 MB)
when terminated. That is not evidence that the encoder test failed. The previous
budget was too tight for that observed dependency workload.

The main CI workflow now pins Ubuntu 24.04 rather than a moving `ubuntu-latest`
(the failing logs used the resolute repositories). Native artifact producer and
consumer jobs stay on the same baseline to avoid introducing a newer-glibc library
into an older test VM. This is a standard hosted VM, not a custom container image.

Qualification installs omit recommended extras and request GTK development packages
only in the Flutter runner; native-only runners retain their actual graphics,
PipeWire and X11 test prerequisites. The current install ceiling is 240s, with
60s for update, 10s termination grace each, and a six-minute step safeguard.
Network/lock bounds, no automatic retries, fatal setup failures, all test bodies,
and the 20-minute job ceiling remain unchanged. This supersedes the initial 120s
install/four-minute step budget above; actual setup durations must still be
validated on the pinned image rather than assumed.

### Superseding mitigation: prepared dependency artifact

The install-budget approach above is replaced by the
[offline dependency artifact](qualification-dependency-artifact.md). Live package
resolution/download is performed once in an isolated preparation job and cached
against the exact image/contract. Qualification and internal audio setup consume
checksummed local transactions with network disabled; they no longer compete for
mirror downloads. Earlier time-budget descriptions are investigation history,
not the current dependency delivery mechanism.

### LTS portal fixture investigation

The offline dependency producer and fresh-consumer preflight passed at `e8975a2`.
A separate headless Ubuntu 24.04 test still failed during normal (1x) server setup
with a portal request rejection, before any PipeWire capture. The fixture now uses
an isolated XDG configuration, explicitly exports its Wayland session type, owns
its ScreenCast backend/frontend processes, waits for their D-Bus names and retains
both portal logs. Production portal errors include the failed setup phase. These
are fixture isolation/diagnostic changes, not removal of consent or geometry
assertions; native and full validation must pass before they are considered proven.

The isolated 24.04 fixture confirmed that ScreenCast `Start` failed with a backend
`Operation not permitted`. The native Rust matrix is restored to its original
`ubuntu-latest` runner, where the scaled capture test previously passed. The
separate offline package producer, preflight and qualification consumers stay on
24.04. This restores the original native test environment, not a claim that the
24.04 backend failure is fixed.

### Oversized captures

The server now fits captures to OpenH264's landscape 3840×2160 / portrait
2160×3840 envelope before encoding. It preserves aspect ratio to even-pixel
rounding, does not upscale, and uses bilinear filtering only when needed. For
example, 3840×2400 is announced and encoded as 3456×2160. Capture dimensions and
logical monitor metadata remain separate: native damage is evaluated at capture
size, while a later source resize or revocation still ends the stream even if
that resize would round to the same coded size. This addresses encoder admission,
not a guarantee of 90 fps at that size.

### Diagnosing slow high-resolution streams

The real `3840×2400` Wayland smoke test streamed at `3456×2160` to both viewers,
but the server reported mean `encode` of 165 ms. This field includes both
resizing and the codec path. At 90 fps the entire frame budget is 11.1 ms;
peer queue-reservation wait was negligible in that report. Static-frame
suppression means total encoded frames alone do not measure moving-scene
throughput. A retained stream can also report its timing when its lease expires,
while a newer stream is running.

Use `--max-video-size 1920x1200` to cap coded pixels without changing display
mode or logical input. The limit is a bounding box, respects the codec envelope,
and never upscales. With 3840×2400 input this chooses the optimized 2× path.

The additive fields in `M4_PIPELINE_JSON` are `session_id`, `source_size`,
`coded_size`, `target_fps`, `scale_and_convert`, and `codec_path`. Match `session_id`
to the stream-start line. `scale_and_convert` measures preparation of resized
I420 in bands; it is empty without resize. For a scaled stream `codec_path`
measures the encoder consuming prepared I420. Without scaling, it still includes
RGB packing/conversion. The existing `encode` reports the combined cost. Compare
these stages alongside capture, pixel comparison, and queue wait. Run one client
at a time with the same moving content and server flags; close it normally or
wait for its retained lease to end before taking the next run.

The scaled path filters RGB in bands, writes directly to reusable I420 planes
using the existing color conversion, then feeds those planes to OpenH264. On
x86-64 it uses SSE2 bilinear filtering, with an AVX2 exact half-size path where supported.
Other architectures use the same integer filter without that acceleration.
PipeWire packed RGB remains the negotiated capture format; any direct YUV or
DMA-BUF support needs separate compositor validation. PipeWire RGB row compaction
and normalization now reuse the source allocation rather than allocating a
second full frame.

The standalone local probe used a synthetic 3840×2400 BGRA source, warmed
buffers and ran 30 samples in each of three sequential comparisons. Median
resize plus RGB-to-I420 preparation was 14.5–14.8 ms at 3456×2160 and 2.14–2.18 ms
at 1920×1200 on the sandbox Xeon. This uses the production filtering and
color-conversion modules but excludes PipeWire, OpenH264, and delivery. It is not
an end-to-end FPS or latency result.

For the server-side capture-to-wire comparison, build the release server and run:

```sh
xvfb-run -a -s '-screen 0 3840x2400x24 -extension DAMAGE' python3 scripts/probe-oversized-stream.py
```

The probe runs both coded sizes sequentially on the same 3840×2400 X11 display,
with changing synthetic colors and a loopback receiver. It checks frames and
geometry, not an FPS threshold. Its report separates capture, filtering plus
conversion, encoding, and receiver cadence; it does not exercise Wayland,
real desktop content, decoding, or presentation.

### Sharing capture pixels and isolating software encode

The server keeps a shared immutable reference to the latest PipeWire frame
rather than cloning its pixel buffer on each observation. PipeWire's copy into
process-owned storage still happens before the producer can recycle its buffer.
A previous allocation can only be reused when no consumer or comparison history
holds it. An observation has its own timestamp so periodic refresh still works
on a static desktop. Only a publication that already produced encoded output can
bypass the visible-pixel comparison by identity. New publications still go
through the comparison, even if PipeWire repeated the same pixels. Geometry
checks, revocation, forced reconnect refresh, and codec frame-skip tuning are
unchanged. `same_publication_skipped` is a subset of `unchanged_skipped`.

The separate 1200p software codec probe prebuilds the same I420 frames for all
profiles. It compares balanced/fast, two/four threads at two slices, and two/four
slices at two threads, with frame skipping disabled. Profiles run sequentially
and in reverse order on the second pass. It decodes every output, checks a
forced refresh with a new decoder, and reports encode-only timing, payload
bytes and sampled RGB error for moving text and color tiles. It has no fps
threshold and excludes capture, scaling, transport, and decode from encode
latency. It does not adjust OpenH264 defaults, prove 60 fps on real Wayland, or
require installing GPU drivers.

```sh
cargo run --release -p foss-rdp-server --example prepared_encoder_probe -- prepared-encoder.json
```
