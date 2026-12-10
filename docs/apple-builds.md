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
Flutter/Metal app or Xcode build tools work there. No Darling test has been run
for foss-rdp yet. ARM instruction emulation and Darwin framework compatibility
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
restrictions; actual execution is performed on GitHub Actions. SDK-free Rust
cross-linking against Darling and subsequent GUI viability remain to be proven.
