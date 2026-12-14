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
