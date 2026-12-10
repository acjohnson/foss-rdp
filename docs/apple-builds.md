# Apple build options and verification boundaries

## Current state

A single hosted macOS ARM runner builds iOS, tests the Rust workspace, and builds
and smoke-tests the macOS Flutter bundle. Linux, Windows, and Android still wait
for that job before a synchronized eight-asset edge release. Consolidation reduced
runner demand but has not eliminated GitHub's ARM capacity timeouts.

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
| Network/stream/decode behavior through this Darwin dylib | Not tested yet |
| Flutter app build, launch, rendering, keyboard/pointer | Not tested yet |
| ARM64 Apple artifacts and runtime | Not tested yet |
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

1. Extend the real-dylib probe to connect to a Linux test server and decode frames,
   validating threads, sockets, timers, and codec execution under Darling.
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
