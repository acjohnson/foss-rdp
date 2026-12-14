# Offline qualification dependency artifact

Qualification runners must not resolve or download OS packages from live mirrors.
The previous per-runner APT/time-budget approach is superseded by a prepared,
checksummed dependency artifact.

## Preparation and reuse

A separate `qualification-packages` job runs on the same Ubuntu 24.04 hosted image
as the native artifact producer and qualification consumers. It selects using the
same whole-PR planner; a no-work selection does not download/prepare dependencies.

On a cache miss it resolves and downloads an APT transaction once, records SHA256
checksums, package requests, image/version/architecture and a hash of the complete
installed dpkg baseline, and **actually installs that transaction offline** to
verify it. It then prepares and validates the next audio transaction against the
resulting state. The three profiles are:

1. Base: graphics, Flutter GTK, X11 tooling, PipeWire development dependencies.
2. Audio PulseAudio: the original first audio acceptance daemon/tools.
3. Audio PipeWire-Pulse: the original second daemon configuration.

Audio profiles remain sequential because PulseAudio and PipeWire-Pulse package
sets may conflict. Do not flatten them into an unverified simultaneous install.
The preparation runner is disposable and runs no benchmark comparisons.

Cache keys include exact hosted-image version/architecture and the preparation
script hash (which includes package requests). No broad restore keys permit a
nearby image or old contract. Changes to the runner image or package contract
therefore rebuild the bundle. Cached files are published as the workflow's
`qualification-dependency-packages` artifact. A first build still depends on
mirrors, but that dependency is isolated to one preparation job, not nine test
runners. Subsequent cache hits bypass mirror access entirely. GitHub may evict
caches; an evicted bundle is rebuilt, never silently approximated.

## Consumption

Active qualification runners download the same artifact. Before installing,
`qualification-packages.py` requires the same distribution/release, hosted image
family and architecture, plus an exact checksum/file inventory and package-request
contract. After offline installation, every requested package version must equal
the version recorded by successful preparation. APT must satisfy dependencies from
local archives and already installed packages; missing dependencies cannot trigger
a network fallback. Missing/corrupt files, incompatible distributions or wrong
required versions fail closed with specific diagnostic context.

The complete initial dpkg fingerprint and exact image revision are retained as
provenance and printed during verification, not required to be identical. Hosted
VMs with additional unrelated tools can still satisfy the same dependency contract.
The initial whole-system equality gate was over-constrained and rejected several
consumers after preparation passed. Regression tests now distinguish unrelated
inventory drift from architecture/distribution and required-version mismatches.

APT consumes local `.deb` files with **`--no-download` inside an isolated network
namespace (`unshare --net`)**. It cannot fall back to a mirror. Local installation
still configures system packages; this is a portable package artifact rather than
a full VM snapshot, and no claim of zero installation CPU time is made. Existing
job ceilings remain emergency safeguards, not the dependency distribution design.

The audio test setup lines now apply their prepared profiles offline; the renderer
setup line verifies the prepared package contract. Every original measurement,
fixture, threshold, horizon, repetition and test assertion remains intact. SHA256
preservation tests normalize only those three specifically reviewed provisioning
substitutions in addition to existing IDs/conditions.

The dependency artifact is explicitly excluded from release inventory. Failures in
preparation prevent the qualification matrix from succeeding; inventory still
requires the complete matrix. No package failure is accepted as a benchmark pass.

## Scope and validation

This change covers the nine qualification runners, including their internal audio
and renderer provisioning. Other build jobs' dependency installation is not yet
migrated. It does not introduce Docker privileges or change graphics/audio test
isolation; the tests still run directly on hosted VMs.

Local tests cover compatible OS/architecture and exact required-version matching, checksum changes/missing/extra
files, enforced offline invocation, separate audio profiles, and workflow wiring.
Full CI must verify fresh preparation, local installation and all 35 real steps.
A later cache-hit run must establish observed reuse; do not infer successful cache
reuse from the existence of the YAML cache key alone.

## Offline archive handoff regression

The first preparation run downloaded packages successfully but failed its offline
installation check. APT's `--no-download` also prevents staging local file arguments
into a different archive cache. Offline consumers now explicitly set
`Dir::Cache::archives` to the verified bundle directory, rather than relying on
APT's default archive location. Mirror fallback remains prohibited.

A real APT/dpkg regression (not a mocked subprocess) builds an epoch-versioned
fixture `.deb`, uses an empty repository list, isolated APT configuration and a
disposable dpkg root, demonstrates failure with an unrelated empty archive cache,
and requires successful configuration from the explicit bundle cache. It never
changes the host package database. The `_apt` unsandboxed-download warning observed
during preparation was not the fatal installation error.

Before nine-runner fan-out, a separate fresh-consumer preflight job must install
all three offline profiles successfully. This exercises transfer from the producer
to another VM (also on cache hits), rather than validating only the producer's own
state. A bad artifact blocks fan-out instead of producing nine copies of the same
setup error. No-work selections skip preparation/download/install in both jobs.

## Job-local reuse outside qualification

Desktop build and screenshot capture now install one combined package contract.
The native macOS, Flutter macOS, and iOS cross-builds each cache their own required
host dependencies, as does scheduled stability soak. These jobs use the same
manifest and offline installer via the `cached-apt` composite action, but do not
wait for qualification dependency preparation or share its audio profiles. They
retain the original runner OS, APT recommendation policy, and runtime assertions.

On a miss, each job resolves its own profile and installs the verified transaction
once. On an exact cache hit it verifies and installs offline, without `apt-get
update` or mirror fallback. Keys include profile, hosted image revision, dpkg
architecture, and installer hash. The archive is kept outside the checkout to
avoid recursive SDK cache scans. The action logs the mode and elapsed time for
cold/warm comparisons; no fixed speedup is assumed. PR caches are scoped to the PR
merge ref; main and scheduled jobs can populate their own caches after merge.

The standalone stability workflow now soaks for two minutes each on clean and
impaired loopback, retaining 50 reconnect churn cycles per profile, resource
checks and reports. Four minutes is the time spent in the two soak windows, not
the entire step: setup, churn, teardown and reporting are additional. The step
has a ten-minute ceiling; other qualification and stability tests are unchanged.
