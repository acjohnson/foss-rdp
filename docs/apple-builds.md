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
