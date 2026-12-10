# Apple build options and verification boundaries

## Current state

A single hosted macOS ARM runner builds iOS, tests the Rust workspace, and builds
and smoke-tests the macOS Flutter bundle. Linux, Windows, and Android still wait
for that job before a synchronized eight-asset edge release. Consolidation reduced
runner demand but has not eliminated GitHub's ARM capacity timeouts.

## Latest Metal compatibility probe

Run [48673046400](https://github.com/acjohnson/foss-rdp/actions/runs/48673046400)
(`c160741`) tested an isolated addition of the missing
`MTLCommandBufferEncoderInfoErrorKey` NSString constant. The guest checked its
UTF8String value and that the original `MTLCreateSystemDefaultDevice` export
remains reachable. The actual engine then advanced to a new unresolved symbol:
`_OBJC_CLASS_$_MPSImageBilinearScale` in MetalPerformanceShaders. This is still a
**failed engine load**, not an app build, launch, render, or input result.
Runtime, real project streaming, and both ARM static-object jobs still passed.

The constant extension is confined to the disposable GUI experiment. A Mach-O
re-export preserves the original Metal backend; no GPU entry point is replaced.
The original and experimental hashes, exports, dependencies, and runtime log
are retained as evidence. LLVM's install-name tool rejected upstream's
`LC_SEGMENT_SPLIT_INFO`; the experiment now uses a bounded, equal-length
LC_ID_DYLIB-only rewrite that preserves other bytes. Three new local tests
cover thin/fat inputs and malformed-input rejection (32 total tests pass).
These modified unsigned binaries must never be used as release artifacts.

The new blocker is substantive: Flutter Impeller's `BlitPassMTL::ResizeTexture`
constructs `MPSImageBilinearScale` and encodes a texture resize. Darling's current
MPS headers explicitly state that image kernels are not implemented. Merely
exporting an empty class would not demonstrate working graphics. Next work
must implement and pixel-test the required operation, or investigate a genuine
supported rendering path; do not substitute a successful no-op. Screenshots
remain on hold and production Apple/eight-asset release gates are unchanged.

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
commit `23d7593`, gives the following results. **The overall workflow is red**
because the real Flutter engine loader check fails; this is not hidden behind
`continue-on-error` or reported as release-ready.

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

### Flutter engine: exact current blocker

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


### Newer coherent Darling: Metal is the current GUI blocker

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

That is the **current proven blocker**, superseding the old release's Swift/LFS
and crypto failures above. It establishes that updating the packaging/runtime
alone is insufficient. No GUI or Flutter app shell has launched; loader success,
rendering correctness, and a complete release build are still unproven. We do
not add guessed constants, fake successful Metal calls, or disable missing-symbol
checks to manufacture a pass. A proper upstream Metal implementation/compatibility
fix and subsequent actual rendering tests are needed before this can replace
our macOS Flutter gate. Other missing APIs may appear after this one is fixed.

Important reproduction/security limits:
- `probe-flutter-container.sh` is for disposable hosted runners only. Darling
  needs nested namespace/mount operations; its container is privileged. Do not
  use this recipe on a persistent/shared host or with sensitive mounts/secrets.
- The guest runs as a non-root user. Git checkout credentials are not persisted,
  and the read-only artifact-download token is unset before guest execution.
- Darling falls back from nested overlayfs to its own copy-mode prefix inside
  the container. The observed fatal error is the Metal symbol, not that fallback.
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
2. **Flutter:** blocked at real engine loading by missing Metal API support;
   app build, launch, and rendering are **not complete**.
3. **ARM64/iOS:** real static-library builds and platform audits passed, but
   final dylib/app links, ARM runtime, iOS app packaging/signing, and device
   behavior are **not complete**. Darling's macOS layer is not an iOS simulator.

No production Apple assets have been replaced with experimental static libraries,
no old assets are relabeled as new builds, and no Apple release gates are removed.
Screenshots remain on hold.
