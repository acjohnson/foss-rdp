# Apple build options and verification boundaries

## Current state

**No workflows use macOS runners.** Hosted execution is restricted to Ubuntu
and Windows, including manual runs and reusable workflows. The CI desktop matrix
contains Linux/Windows only; the old native macOS/iOS steps have been removed,
not merely hidden behind a disabled condition. A dependency-free workflow policy
test rejects macOS hosts and unauditable runner expressions.

The Linux-hosted genuine ARM64 Flutter macOS release AOT/signing/static-audit
pipeline remains enabled, as do the Linux-hosted Apple experiments and Rust
cross/static-object checks. A job with “macOS” in its build/product name is not a
macOS runner: check its `runs-on`, which is Ubuntu for those pipelines.

Removing native runners intentionally suspends native macOS workspace execution,
macOS Rust server/CLI release archives, and complete iOS app packaging. iOS Rust
static objects are **not** a packaged app. The rolling edge release has six
assets rather than eight and removes the two obsolete native-only asset classes
on its next successful publication. Historical release evidence below remains
valid for its recorded revision; it does not imply these retired gates still run.
Runtime/presentation, physical Apple devices, Gatekeeper and notarization are not
certified by the Linux static checks.

## Current hard block: Flutter's shaders need missing compiler support

[Run 48693996854](https://github.com/acjohnson/foss-rdp/actions/runs/48693996854)
(`953ea3e`) establishes a **real rendering hard block in the pinned upstream
compiler stack**, not another missing export, Dart build failure, or event-loop
problem. This is not a claim that implementing those compiler features is
impossible; it means the current runtime cannot render this app faithfully and
does not establish equivalence with native Mac runtime validation.

- **Native pointer translation is now corrected in the isolated probe.**
  Cocotron's pinned `NSView` backing transforms scaled without accounting for a
  flipped view. Flutter's native controller expects unflipped backing coordinates
  and deliberately negates Y. `view-backing-fix.m` supplies reflected/scaled
  rectangle transforms and their inverse as an experimental NSView category,
  linked only into the probe. It has detached real-NSView point checks plus pure
  rectangle round-trip checks at 1×/2× for flipped/unflipped views. The actual
  NSApplication→NSWindow→Flutter→Dart path now delivers `(480,320)` and the X key
  correctly, with no negative-coordinate workaround or Dart event injection.
  No physical-Mac/high-DPI host conformance or full input behavior is claimed.
- **Impeller is blocked by real AIR translation.** A separate native Linux
  reproducer builds the exact pinned Iridium sources (diagnostic text additions
  only), extracts bounded/deduplicated Metal libraries from the actual matching
  Flutter framework, and independently reproduces `unsupported LLVM value kind
  0`. It does not involve Darling's windowing, our AppKit correction, or our MPS
  implementation. No compiler replacement is installed in the guest. Fixing this
  requires a correct AIR→SPIR-V translation implementation with compiler tests,
  not ignoring an unknown value or supplying an arbitrary constant/result.
- **Skia is independently blocked by real MSL compilation.** Its audit has **no
  missing positive markers**: native geometry, actual Dart app startup/frame-build,
  raster timing, timers, intended pointer coordinates, key, and completion all
  occur. Nevertheless it correctly fails on the unsupported pointer-containing
  `Globals` value struct and texture/sampler-containing `sampler2D` value struct.
  A raster timing callback must not be mistaken for correctly compiled shaders
  or a correct frame. Switching renderers is therefore not an adequate fix.
- Runtime, project FFI streaming/decode/reconnect, both ARM object audits, and
  MPS/official engine loading still pass in the same run. Both app gates remain
  **visibly red**, without `continue-on-error`. The native reproducer is green
  only because it verifies the expected compiler failure; its job name and
  notice explicitly say this is **not rendering success**.

The compiler reproducer records the immutable source revision, source archive
SHA-256, LLVM version, actual engine revision/framework hash, each extracted
library's offset/size/SHA-256, translator exit code, and enriched diagnostics in
`apple-linux-shader-reproducer`. It publishes logs/metadata, not shader payloads,
source dumps, screenshots, or a binary app. Its extractor has malformed-boundary
and deduplication tests; the local Python suite now has **38 passing tests**.

The remaining substantial work is upstream compiler lowering/translation plus
regression tests against these real shader inputs, followed by genuine frame
presentation validation and integrated-session/release-build validation. Until
then, this experiment is **hard blocked for a usable rendered Flutter client**.
No production Mac job, release asset, or synchronized eight-asset gate changes.
Screenshots remain on hold.

## App-shell follow-up: Dart executes; shader compilation still blocks rendering

After PR #12 merged, the next probe built the **real project's debug Dart kernel
and assets on Linux**, constructed an x86_64 macOS `.app` shell with Linux LLVM,
and ran the official matching **debug** Flutter framework under Darling.
No Apple SDK, `xcodebuild` impersonation, placeholder Dart app, or screenshot is
used. Production `lib/main.dart` is unchanged: the opt-in
`flutter/tool/apple_runtime_probe.dart` installs diagnostics and calls its real
`main()`.

[Run 48689801878](https://github.com/acjohnson/foss-rdp/actions/runs/48689801878)
(`fb25a91`) passed the initial startup-only gate: AppKit, FlutterEngine instance,
native window, Dart main, first framework frame-build callback, a two-second
Dart timer, and bounded native event-loop completion. **That callback does not
mean a frame was rasterized or presented.** Later logs expose renderer errors
while those startup markers still occur; the initial green gate must not be
used as rendering evidence.

[Run 48690907754](https://github.com/acjohnson/foss-rdp/actions/runs/48690907754)
(`737217c`) explicitly separates two renderer paths and fails both app gates:

| Boundary | Impeller (explicit default) | Skia (explicit alternative) |
| --- | --- | --- |
| Real Dart kernel/assets built on Linux | Passed | Passed |
| Native shell linked and real Dart main/timer executed | Passed | Passed |
| First framework frame-build callback | Received; not presentation | Received; not presentation |
| Synthetic native X key delivered to Dart | Received | Received |
| Synthetic native pointer at intended coordinates | Failed: `(480,-320)` rather than `(480,320)` | Same failure |
| Engine raster timing callback | Missing | Received; shader failures still present |
| Shader/render path | Failed | Failed |
| Visible presentation / hardware or X11 input | Not proven | Not proven |

Exact rendering blockers:

```text
Impeller:
Iridium: translation failed: unsupported LLVM value kind 0
Could not create shader library: The library could not be translated
Could not create Metal context.
Failed to create platform view rendering surface

Skia:
mslc could not compile the source: a pointer field in value struct "Globals" is not lowered yet
mslc could not compile the source: the member "tex" of "sampler2D" is a texture2d<half>, which has no memory layout
```

Skia is requested using the engine's real `FLTEnableImpeller=false` bundle key,
not by suppressing compiler errors or replacing shader output. Its raster timing
callback is explicitly **not** accepted as evidence of a correctly rendered UI.
The pinned backend sources for a focused compiler reproducer are
[Indium/Iridium](https://github.com/darlinghq/indium/tree/a0c2ea82f35c63a0804954a012221f12da85f1ee)
and [mslc](https://github.com/darlinghq/mslc/tree/ceedcbe7a35692d1609f90a26a12f7640728e02e).
A tested translation/compiler fix is needed; exporting more symbols cannot
solve these shader failures.

Earlier full verification [48691814232](https://github.com/acjohnson/foss-rdp/actions/runs/48691814232)
(`a2ca83a`) reproduces both shader failures with **native root and Flutter view
bounds explicitly verified as 960×640** after window appearance. The pointer
still arrives at `(480,-320)`, so merely giving the shell a nonzero view does not
fix coordinate translation. No negative-Y workaround is accepted. Skia's JSON
correctly lists both shader compilation errors and the missing intended pointer
marker; Impeller remains blocked before raster timing. Runtime, real FFI streaming,
both ARM audits, and the independent MPS/engine-loader job all pass in that run.
The workflow is **red because the new app/render gates genuinely fail**.

### Probe scope and safeguards

- `build-flutter-assets.sh` enforces the project's pub lockfile and invokes
  `flutter build bundle --debug --target-platform=darwin`. This is a **JIT debug
  experiment**, not an AOT/release build or a replacement for Flutter's supported
  Xcode app builder. Engine versions and all asset/framework/shell digests are
  retained. There are no plugins to register in the current project.
- `probe-flutter-app.sh` constructs only the experimental bundle, with the
  matching debug `FlutterMacOS.framework`, resources, and a minimal native
  AppKit runner. The release-engine loader/MPS checks remain a separate job.
- Synthetic mouse/key events are posted to **NSApplication's event queue** and
  traverse the native window/responder/Flutter path. They are not direct calls
  into Dart. A low-level key event alone is not proof of text entry, all key
  semantics, or real host X11/hardware translation. No remote server is contacted;
  this phase exercises the actual connection screen, not an integrated session.
  The Rust FFI is still tested separately, not bundled/integrated by this shell.
- The strengthened auditor requires native geometry, startup, frame-build,
  raster timing, timer, intended pointer coordinates, key, and clean completion.
  It rejects Flutter errors, error widgets, unhandled exceptions, **and plain
  Skia/mslc shader compilation errors**, even if all positive markers exist.
  Its JSON always leaves visible presentation, host input, and release proof
  false. Local Python tests at that revision totalled **36**, including false-pass rejection.
- Root/Flutter view sizes are explicitly restored and checked after native
  appearance (960×640 passes) to investigate the inverted pointer coordinates without relaxing the expected
  coordinates. Geometry/pointer failures must remain visible, not compensated
  by accepting a negative Y or bypassing the native responder chain.
- New app jobs are a fail-fast-disabled Impeller/Skia matrix with separate log/
  JSON/hash artifacts (`apple-linux-flutter-app-startup-<renderer>`), bounded
  execution, and **no screenshots or binary app publication**. The original
  container/token/non-root isolation limits below still apply.

The later probe fixes the tested backing-coordinate translation, but promotion
still requires a faithfully implemented shader path and independent evidence of
presentation. A debug shell starting
Dart is useful progress but not a working release app. Apple production jobs and
the synchronized eight-asset release gate remain unchanged.

## Earlier milestone: real MPS resize and official Flutter engine load pass

[Run 48688435864](https://github.com/acjohnson/foss-rdp/actions/runs/48688435864)
(`62d0aa1`) is **all green**: runtime, real project dylib/network/decode/reconnect,
both ARM static-object audits, the real MPS compute/readback gate, and official
matching Flutter macOS engine `dlopen`. Its GUI check explicitly records:

```text
Real MPS bilinear compute readback passed 48 shared/private texture cases and 5 rejection tests; official Flutter engine dlopen passed. No app launch/render claim.
```

This supersedes the missing Metal diagnostic-key and MPS-class loader failures
below. The app-shell follow-up above subsequently reached real Dart startup,
but not correct rendering/presentation. Screenshots remain on hold.

### What the compatibility additions actually do

- `extend-metal.sh` exports a real `NSString` for
  `MTLCommandBufferEncoderInfoErrorKey`, independently defined with this value in
  [PureDarwin](https://github.com/PureDarwin/PureDarwin/blob/0e59641d2b3c676192195c5d7a1b332f41ff1288/src/Tools/pdmtl/objc/MetalExtras.mm).
  A guest probe checks its UTF8String and the preserved device API export.
- `extend-mps.sh` adds `MPSImageBilinearScale` with a **real compute shader**.
  This matches the init/encode calls used by Flutter Impeller's
  [ResizeTexture](https://github.com/flutter/flutter/blob/c4c314ae4a368b818a96397b99277ae5b911761c/engine/src/flutter/impeller/renderer/backend/metal/blit_pass_mtl.mm).
  It compiles the shader with Darling's actual Metal compiler, creates a compute
  pipeline, and encodes texture reads, bilinear interpolation, and texture writes
  onto the caller's command buffer. It does not CPU-copy a private texture or
  commit/wait on the caller's command buffer.
- Supported subset: nonempty, single-sample 2D RGBA8/BGRA8 unorm textures on one
  device, default pixel-center mapping and edge clamping, with appropriate shader
  usage. No in-place operation, sRGB/float/other formats, custom transforms,
  regions, or full MPS API conformance is claimed. Invalid resources/formats/usage
  and compilation/pipeline failure fail explicitly; other unsupported selectors
  retain Darling's fail-fast behavior, not a successful no-op.
- `mps-resize-probe.m` executes and completes actual command buffers, reads back
  every output pixel, and compares all four channels to an independent
  double-precision CPU reference (one-byte rounding tolerance). It tests identity,
  upscale, downscale, odd dimensions, singleton axes, all four RGBA/BGRA format
  pairs, and both shared and **private** textures. Private cases upload/read back
  through real blit encoders in the same command buffer. Five rejection tests
  cover missing arguments/device, in-place operation, destination usage, and R8.
  This verifies the intended interpolation, not full equivalence to Apple's MPS
  on physical Macs or application-level presentation.
- Both additions are Mach-O re-export layers retaining the original frameworks.
  Original/modified hashes, exports, dependencies, runtime logs, framework engine
  revision/hash, and the container digest are retained as experiment evidence.
  No unresolved-symbol suppression or fake Flutter engine is used.

LLVM's install-name tool rejected upstream's `LC_SEGMENT_SPLIT_INFO`, so the
experiment uses a bounded, equal-length LC_ID_DYLIB-only rewrite preserving other
bytes. Thin/fat and malformed-input tests were included in the **32 local Python
tests at that milestone** (36 with the app auditor). The small ABI header is SDK-free and confined to this x86_64
probe. Modified unsigned frameworks must never be used as release artifacts.

First implementation run [48687928405](https://github.com/acjohnson/foss-rdp/actions/runs/48687928405)
(`bd59698`) already passed 24 shared-texture cases and engine loading, but its
separate streaming job failed during dependency installation before project
compilation; it must not be described as an all-green workflow.

## Can Linux replace the Apple runner?

There is a real Wine-like project: [Darling](https://github.com/darlinghq/darling).
Its upstream README describes a Mach-O loader, Darwin interface emulation, and
framework reimplementations; GUI support is still in active development. This
is a legitimate **experimental smoke-test candidate**, not evidence that our
Flutter/Metal app or Xcode build tools work there. The Linux-only runtime and actual project dylib ABI probes now pass; see the
verified experiment below. ARM instruction emulation and Darwin framework compatibility
are separate requirements; satisfying one does not satisfy the other.

[OSXCross](https://github.com/tpoechtrager/osxcross) provides a Linux-hosted macOS
cross-toolchain, including ARM64 targets. It needs a packaged macOS SDK. A future
experiment could compile the Rust core/FFI and inspect Mach-O architecture,
dependencies, deployment targets, and exported ABI symbols. It must use an SDK
obtained and used under applicable Apple terms, not an unreviewed SDK mirror.
It does not by itself provide the supported Flutter/Xcode app build pipeline or
iOS packaging and runtime validation.

A useful no-Mac experiment would:
1. Run portable Rust, codec, protocol, and FFI behavior tests on Linux.
2. Cross-compile Apple Rust artifacts with an appropriately provisioned SDK.
3. Validate Mach-O metadata, dynamic dependencies, and expected exported symbols.
4. Attempt a small x86_64 FFI harness under Darling, recording unsupported APIs.
5. Only attempt Flutter GUI smoke tests after that harness works; label results
   as compatibility-layer results, not real macOS verification.

This could improve best-effort coverage, but is not yet a substitute for a real
Apple build. It cannot honestly establish Metal rendering, signing, OS permissions,
audio devices, or launch behavior on actual macOS/iOS. Full macOS VM experiments
also require separate host, licensing, and acceleration consideration; adding QEMU
alone is not a reliable CI shortcut.

## Practical ways to unblock edge

- Separate Linux/Windows/Android edge publication from Apple publication, each
  release identifying its own commit. This removes Apple runners from the fast
  release path without pretending Apple artifacts have been freshly rebuilt.
- Try Intel Mac runners and cross-compile ARM release assets; execute Intel tests
  and explicitly mark ARM runtime checks as absent. Queue availability still
  needs measurement; toolchain/Flutter architecture support must be verified.
- Dedicated Apple capacity avoids the shared queue but requires provisioning.

No release-gate change is part of the icon work. Removing Apple runners entirely
without a working replacement means discontinuing fresh Apple builds, not merely
changing the test runner. That tradeoff needs an explicit decision.

## Runnable experiment (PR #12)

Screenshots are on hold. The isolated **Apple on Linux experiment** workflow
runs on changes to its scripts/workflow, or manual dispatch once available on
main. It uses an Ubuntu 24.04 x86_64 hosted Linux runner, not a Mac. Current
release gates are unchanged until replacement coverage is demonstrated.

Stage one installs only the CLI closure from Darling `v0.1.20260608`, verifying
archive SHA-256 `27469ef3932da2e91dd7fb34b70e3628a3e54b7af9fb5480051f44af35eca1fd`.
This packaged release's README cautions that most GUI applications do not run;
newer upstream development claims must not be attributed to this pinned binary.
Its glibc >= 2.38 / libfuse2t64 dependencies rule out Ubuntu 22.04 (confirmed by
the first experiment run). Installation does not bypass dependency checks.

Stage two uses clang/lld to compile a real **Mach-O x86_64** C probe against
Darling's own `libSystem.B.dylib`. It checks shell startup, allocation/free, and
execution with success markers and bounded timeouts. No Apple SDK, Xcode, or
unreviewed SDK archive is downloaded. No Linux ELF binary is substituted for a
Darwin executable. Logs and probe artifacts are retained as `apple-linux-experiment`.

Local reproduction requires a disposable Ubuntu 24.04 host with sudo, GitHub CLI,
and permission to use the container/namespace facilities Darling needs:

```sh
bash scripts/apple/install-darling.sh /tmp/darling-install
bash scripts/apple/probe-darling.sh "$PWD/experiment-results"
# Once an actual x86_64 foss-rdp macOS dylib can be cross-built:
bash scripts/apple/probe-darling.sh "$PWD/experiment-results" /path/to/libfoss_rdp_ffi.dylib
```

The optional dylib probe calls the real exported version function and verifies
null-host error allocation/free through the C ABI. It does not exercise network,
video decode, Flutter, Metal, ARM, or iOS. A libc-only pass is a first milestone,
not validation of the project dylib. Results are reported by layer, with failures
kept visible rather than converted to a skip/pass.

The sandbox cannot download the upstream release asset due to outbound host
restrictions; actual execution is performed on GitHub Actions. SDK-free Rust cross-linking and a minimal actual-dylib ABI probe now pass.
Flutter GUI viability and the remaining Apple release paths are unproven.


### Verified result: actual project dylib on Linux

[Experiment run 48658536401](https://github.com/acjohnson/foss-rdp/actions/runs/48658536401)
passed both jobs at commit `f415f11`:

| Gate | Result |
| --- | --- |
| SDK-free C Mach-O compile and execution under Darling | **Passed**, 25-second job |
| Actual `foss-rdp-ffi` release cross-build for `x86_64-apple-darwin` | **Passed** |
| Confirm resulting dylib is x86_64 Mach-O | **Passed** |
| Load actual dylib and call `frdp_version` | **Passed** |
| Null-host error allocation/free through `frdp_ping` / `frdp_string_free` | **Passed** |
| Network/stream/decode behavior through this Darwin dylib | **Passed in follow-up**, see below |
| Flutter app build, launch, rendering, keyboard/pointer | Not tested yet |
| ARM64 Apple artifacts and runtime | **Static objects passed** in follow-up; runtime not tested |
| iOS build/package/runtime | Not tested yet |

The project cross-build plus ABI job took **1 minute 24 seconds** in this run;
that is not a guarantee or a timing estimate for full Flutter builds.

The working combination is LLVM 18 clang/lld, Darling's runtime sysroot, Rust's
Apple target libraries, and the open-source Darwin C headers bundled in pinned
`ziglang==0.14.1`. The Zig Linux wheel is hash-pinned in
`scripts/apple/requirements.txt`; no SDK mirror or Xcode download is used.
Headers remain under their upstream licenses; they are not vendored into this
MIT repository. LLVM libc++ headers supply the C++ declarations for OpenH264.

The first project attempt failed on missing Darwin C declarations. Zig's headers
resolved that; the last linker failure required an explicit Mach-O platform
version rather than pretending a full Apple SDK exists. Build targets remain
Darwin throughout. Missing symbols are not stubbed, unresolved-symbol errors
are not suppressed, and the probe uses the **actual** library, not a stand-in.

The shared client library no longer brings the CLI viewer's minifb windowing
sources into FFI-only builds. `foss-rdp-client` retains a default `viewer` feature
for normal CLI builds; FFI uses the session library without that feature. This
avoids an unnecessary Cocoa/Metal native-source dependency in the Rust FFI path;
it does not remove Flutter's own GUI dependencies.

Reproduce the project stage after installing the runtime above:

```sh
sudo apt-get install -y libc++-18-dev libc++abi-18-dev llvm-18
rustup target add x86_64-apple-darwin
python3 -m venv /tmp/zig-headers
/tmp/zig-headers/bin/pip install --require-hashes -r scripts/apple/requirements.txt
ZIG_PYTHON=/tmp/zig-headers/bin/python bash scripts/apple/cross-build-ffi.sh "$PWD/experiment-results"
```

### Next promotion gates

1. **Completed for the bounded test below:** connect the real Darwin dylib to a
   Linux test server and decode frames through Darling.
2. Establish a reproducible Linux-hosted Flutter macOS app build, then exercise
   the actual GUI under Darling. A dylib pass does **not** provide an app bundle.
3. Investigate ARM64 and iOS separately; current x86_64 Darwin success proves
   neither. Preserve architecture names and mark compatibility-layer results.
4. Only remove corresponding Mac jobs after replacement artifacts and checks
   exist, or explicitly move unsupported Apple outputs outside the fast release
   gate. Do not silently publish old Apple assets as builds of a new commit.

Screenshots remain on hold. PR checks now cancel superseded revisions to avoid
stacking obsolete Apple jobs; main/manual publication runs are not cancelled by
that concurrency rule. The current eight-asset release gate remains unchanged.


## Follow-up: networking, Flutter runtime, and ARM64/iOS (PR #12)

[Run 48663164705](https://github.com/acjohnson/foss-rdp/actions/runs/48663164705),
commit `23d7593`, gave the following historical results. That workflow was red
because its real Flutter engine loader check failed; it was not hidden behind
`continue-on-error`. See the latest result above for the subsequent loader pass.

| Boundary | Result |
| --- | --- |
| x86_64 Darwin dylib build + basic ABI | **Passed** |
| Native Linux control using the same streaming harness | **Passed** |
| Darwin ping, stream connection, H.264 decode, RGBA validation, disconnect/reconnect | **Passed** |
| ARM64 macOS real Rust FFI static library + object audit | **Passed** |
| ARM64 iOS-device real Rust FFI static library + object audit | **Passed** |
| Official current Flutter macOS release engine loaded in Darling | **Failed: missing runtime symbol** |
| Actual Flutter app shell build / launch / rendering | Not reached |
| ARM64 dylib/executable link, runtime execution, signing | Not reached |
| Complete iOS app build / packaging / device test | Not reached |

### Real network/decoder test

`scripts/apple/stream-probe.c` compiles using the project's public C header.
It loads the actual cross-built Darwin dylib, pings the native Linux server,
connects a stream, queries metadata, polls/validates six decoded frames, frees
them, and disconnects. Three complete cycles must pass. The Linux server uses
real X11 capture of a 640×480 red Xvfb root, OpenH264 encoding, and framed TCP;
the Darwin library handles threads, sockets, waits, and OpenH264 decoding through
Darling. Tests check RGBA geometry, stride/length, alpha, and sample pixel colors
with lossy-codec tolerance. No screen contents are saved. Input is disabled on
the test server; there is no permission/consent bypass.

The runner script first exercises the identical harness against a native Linux
library as a control. Both processes have timeouts, logs, and shutdown handling.
This is still a bounded loopback test, not a physical LAN soak, real display
presentation, input-to-photon measurement, or real macOS verification.

After the existing cross-build and native-server dependencies are installed:

```sh
cargo build --locked --release -p foss-rdp-server -p foss-rdp-ffi
cc -Wall -Wextra -Werror -I crates/ffi/include scripts/apple/stream-probe.c -ldl -o experiment-results/stream-probe-native
xvfb-run -a -s '-screen 0 640x480x24 -noreset' python3 scripts/apple/test-darwin-stream.py --native --output experiment-results/native-control
xvfb-run -a -s '-screen 0 640x480x24 -noreset' python3 scripts/apple/test-darwin-stream.py
```

The cross-build script now also compiles the Darwin streaming harness before
these commands. `-noreset` keeps the known root background between X clients.

### ARM64: what has and has not been established

`scripts/apple/cross-build-arm.sh` builds the **actual** FFI as a static library
for `aarch64-apple-darwin` (macOS 13 target) and `aarch64-apple-ios` (iOS 17
**device**, not simulator). It uses LLVM, Zig's open Darwin headers, and Rust's
target standard libraries, without an Apple SDK. No final app link is attempted.
The archive auditor checks every nonsymbol-table member is an ARM64 Mach-O object,
and that the observed Mach-O platform commands match macOS or iOS respectively.
It rejects wrong architectures, Linux objects, wrong platforms, and malformed
archives. Compiler and audit evidence is uploaded; these are not release assets.

```sh
rustup target add aarch64-apple-darwin aarch64-apple-ios
ZIG_PYTHON=/tmp/zig-headers/bin/python bash scripts/apple/cross-build-arm.sh aarch64-apple-darwin "$PWD/experiment-results/arm-macos"
ZIG_PYTHON=/tmp/zig-headers/bin/python bash scripts/apple/cross-build-arm.sh aarch64-apple-ios "$PWD/experiment-results/arm-ios"
```

Passing this stage is useful for a future iOS static-library build, but does not
provide a linked macOS ARM64 dylib, a Flutter framework/app, signing, or an iOS
runtime. The pinned Darling runtime and execution tests here are x86_64; no ARM
execution/emulation has been demonstrated.

### Historical Flutter engine blocker: old runtime Security symbol

The Linux job fetches the official `darwin-x64-release/framework.zip` matching
the installed Flutter SDK's engine revision, records the version, revision,
archive hash, architecture, and imported dylibs, then tries to load the actual
`FlutterMacOS.xcframework` binary under Darling with a software-graphics Xvfb
session. No custom/fake Flutter engine is substituted, and no screenshots are
taken. This is a **loader boundary** test, not an app-build or rendering test.

The pinned Darling package initially shipped Git LFS pointer text in place of
Swift dylibs. `repair-swift-lfs.py` restores only exact matching pointer files
from the Swift submodule revision referenced by that Darling release
(`471514f4b4985a604b192e1facac9bbc53dedad3`), using upstream's public LFS service.
Size and SHA-256 are independently verified before installation. No GitHub token
is passed to that repair step. The experiment also supplies the Swift rpath and
installs the standard upstream GUI compatibility/stub packages.

After those packaging/search-path repairs, the loader fails with:

```text
Symbol not found: _ccdh_ccn_size
Referenced from: /System/Library/Frameworks/Security.framework/Versions/A/Security
Expected in: /usr/lib/libSystem.B.dylib
```

That is an upstream Darwin runtime/framework compatibility boundary, not a
foss-rdp Dart or Rust compile error. This test does **not** prove it is the only
missing API, or that adding it would make Flutter render. Upstream Darling's GUI
packages themselves contain incomplete/stub APIs, so even a future loader pass
must not be counted as correct rendering, security behavior, or app compatibility.
We do not supply invented crypto implementations, suppress unresolved symbols,
or turn this failure into a pass.

The next meaningful GUI step is to test a coherently rebuilt/newer Darling
runtime (including its crypto/Security and Swift components), then retry the
same engine probe before attempting a Linux-hosted Flutter app-shell build.
That is substantially more work than the successful Rust-library route; no
complete SDK-free Flutter/Xcode replacement has been demonstrated. Apple jobs
and the existing eight-asset production release gate therefore remain unchanged.


### Historical newer-runtime blocker: missing Metal diagnostic key

[Run 48665100748](https://github.com/acjohnson/foss-rdp/actions/runs/48665100748)
tests a coherent newer upstream package set rather than patching private crypto
symbols. The GUI job downloads upstream build `48555276750`, commit
`3604bedb0c0263a9bff3bb1caccf4c0dda487f05`, artifact `16444247757` (`debs`),
with SHA-256 `714fa28653bbbea921b7e8e5e52b31d29576db0857e052400c624300e1060f21`.
It passed download/hash verification, but could not install on Ubuntu 24.04:
its dependencies include newer libxml2 and FFmpeg 8 libraries. The experiment
therefore runs it inside a disposable Ubuntu 26.04 container on a Linux runner.
The container image digest and OS information are recorded with the evidence.

This gets past the older Security-framework failure. The actual Flutter engine
now fails at:

```text
Symbol not found: _MTLCommandBufferEncoderInfoErrorKey
Referenced from: FlutterMacOS (built for Mac OS X 12.0)
Expected in: /System/Library/Frameworks/Metal.framework/Versions/A/Metal
```

That was the proven blocker at that revision, superseding the old release's
Swift/LFS and crypto failures above. The verified NSString addition then exposed
missing `MPSImageBilinearScale` in run `48673046400`; the real compute addition
and pixel tests described above subsequently passed the engine loader. App
startup/presentation, rendering correctness, and a complete release build remain
unproven. No guessed constants, fake successful Metal calls, or missing-symbol
suppression are used to manufacture a pass.

Important reproduction/security limits:
- `probe-flutter-container.sh` is for disposable hosted runners only. Darling
  needs nested namespace/mount operations; its container is privileged. Do not
  use this recipe on a persistent/shared host or with sensitive mounts/secrets.
- The guest runs as a non-root user. Git checkout credentials are not persisted,
  and the read-only artifact-download token is unset before guest execution.
- Darling falls back from nested overlayfs to its own copy-mode prefix inside
  the container. That fallback is not the cause of the historical missing-symbol errors.
- The pinned upstream Actions artifact will eventually expire. Failure remains
  explicit; it is never silently replaced with a different build. A production
  recipe would need a reproducible, appropriately licensed source/runtime supply.
- `repair-swift-lfs.py` remains a reproduction helper for the older release;
  the newer-container GUI job does not mix its older Swift objects into the
  newer coherent package set.

### Acceptance status before any Mac job removal

1. **Networking/video:** passed in a bounded x86_64 Darling test, including a
   native control, decoded pixel validation, and reconnects. Longer soaks and
   physical macOS compatibility are separate questions.
2. **Flutter:** official engine loading, limited real MPS resize, debug Dart
   kernel/assets, a Linux-linked native shell, and actual Dart startup are proven.
   Correct shader rendering, visible presentation, complete host input,
   integrated FFI session, AOT/release packaging/signing are **not complete**.
3. **ARM64/iOS:** real static-library builds and platform audits passed, but
   final dylib/app links, ARM runtime, iOS app packaging/signing, and device
   behavior are **not complete**. Darling's macOS layer is not an iOS simulator.

No production Apple assets have been replaced with experimental static libraries,
no old assets are relabeled as new builds, and no Apple release gates are removed.
Screenshots remain on hold.


### Production release packaging follow-up (PR #13)

Shader support is deferred, not a prerequisite for the Linux compilation and
packaging deliverable. The production Flutter macOS asset now uses the reusable
Linux packaging job; its name and the synchronized eight-asset release stay unchanged.
Run [48697133574](https://github.com/acjohnson/foss-rdp/actions/runs/48697133574)
proved the official macOS `gen_snapshot_arm64`, hosted as x86_64 under Darling,
produces a real ARM64 release AOT Mach-O from production `lib/main.dart`.
The native AppKit launcher and actual ARM64 Rust FFI dylib also link on Linux;
run [48697727375](https://github.com/acjohnson/foss-rdp/actions/runs/48697727375)
additionally passed the public-header FFI export completeness gate. These are
not debug probes relabeled as release builds.

Ad-hoc signing runs with pinned rcodesign 0.29.0 and archive SHA256
`dbe85cedd8ee4217b64e9a0e4c2aef92ab8bcaaa41f20bde99781ff02e600002`.
The independent bundle audit correctly rejected missing Flutter assets: a
subsequent kernel-only `flutter assemble` invocation pruned the shared output
directory. Preparation now uses the release bundle's own kernel and assets,
without that destructive redundant invocation. Final signed-bundle and ZIP
round-trip audits must pass before publication integration is considered done.

The CLI-only Darling dependency set cannot load the generator's Swift Foundation
runtime (missing CoreGraphics); the coherent GUI dependency closure is required
even though snapshot generation uses no GUI or shader compatibility overlays.
Linker warnings about the newer Darling Swift/system SDK stubs remain evidence
of a validation limitation, not proof of compatibility with macOS 13.

**Unvalidated:** ARM64 execution on macOS, visible presentation/rendering, complete
host input, Gatekeeper/notarization, iOS app packaging, and physical devices.
The existing synchronized eight-asset release names remain unchanged. Mac jobs
remain for native CLI/tests and iOS, as detailed below. Screenshots remain
on hold; no runtime or production-readiness claim follows from these build gates.


#### Signed archive acceptance

Run [48699569725](https://github.com/acjohnson/foss-rdp/actions/runs/48699569725)
at `4e4f875` passed genuine ARM64 production release AOT, launcher/Rust linking,
public FFI exports, recursive ad-hoc signing, independent code-page/metadata/
resource checks, dependency/rpath/architecture checks, and ZIP extraction plus
repeat audit. The official engine's `/usr/local/lib/.` developer search path is
removed before signing. The app includes `BUILD-VALIDATION.md` with source and
engine provenance and explicit unvalidated runtime/trust boundaries.

CI now calls this workflow and waits for it before publishing the same
`foss-rdp-flutter-macos-arm64.zip`, alongside the seven other existing assets.
The old Mac-hosted Flutter app build/smoke-test steps are removed; **that native
load smoke test is not claimed as preserved by static audits**. The first main
publication after merge is still needed to establish actual upload integration.
At that historical stage, native macOS CLI/workspace tests and iOS packaging
still ran on a Mac host. The current runner policy above removes those jobs and
their two release asset classes outright; it does not claim unsupported iOS
cross-packaging or substitute static audits for native tests. Runtime/presentation, complete input,
Gatekeeper/notarization, and ARM64 physical-machine validation remain deferred.


#### Integrated CI prerequisites

The first integrated PR check exposed two non-packaging failures: the Windows
hosted image lacked `unzip`, required by Flutter action SDK extraction, and
`flutter analyze` rejected the opt-in runtime probe's relative import into `lib`.
The desktop Windows job now explicitly installs and verifies `unzip` before
Flutter setup; the probe uses the normal package import. Neither fix relaxes
analysis or release gates, and neither changes the production Dart entrypoint.

## iOS package restoration: Linux-hosted release AOT gate

Restoration starts with a separate Linux workflow,
`ios-linux-aot.yml`. It builds the production `lib/main.dart` release kernel for
**iOS**, downloads the matching official `ios-release/artifacts.zip`, and runs
that archive's iOS-targeting ARM64 snapshot generator under Darling. The existing
macOS-targeting generator is not substituted. The independent binary audit must
reject macOS, simulator, x86, static objects, truncated commands and deployment
requirements newer than the proposed iOS 17 minimum. The engine slice is selected
from XCFramework metadata rather than by guessing that every ARM64 binary is an
iPhone binary. Release assets must not contain a debug kernel.

This is an intermediate feasibility gate, **not restoration of the release
package**. Its artifact contains logs/provenance/audits only, not an app download.
There is no change to the rolling release asset list or its obsolete-iOS cleanup.
Remaining gates are native UIKit/Flutter runner and actual Rust FFI executable
linking against an appropriate iOS system ABI, correct flat iOS app/framework
layout and resources, complete public FFI export retention for
`DynamicLibrary.process()`, load-command/dependency and archive audits, and
explicit signing/installation instructions. An unsigned archive is not installable
without downstream signing/provisioning. Device launch/render/input/streaming and
physical acceptance cannot be certified by Linux static checks.

Only after a genuine linked app passes those gates should publication and the
iOS download return. Static Rust libraries, standalone AOT/engine frameworks and
debug assets must never be presented as that restored app.
