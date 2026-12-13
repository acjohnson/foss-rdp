# Android release build reliability

The Android CI job generates its platform shell with the installed Flutter SDK,
then builds the Rust JNI libraries and the release APK. The generated
`settings.gradle.kts` is not a checked-in application configuration. A failure at
its Flutter plugin-loader declaration can originate in the SDK's included Gradle
build rather than an incompatible application plugin.

## Maven HTTP 429

Gradle may report `Could not resolve kotlin-stdlib` / `kotlin-gradle-plugins-bom`
when Maven Central returns **HTTP 429 Too Many Requests**. Changing application
Kotlin versions does not fix that remote rate limit. Flutter's own short retry
can repeat before the limit expires.

CI now uses the managed `gradle/actions/setup-gradle` dependency/wrapper cache to
reduce repeated downloads. It does not cache the entire Gradle home, credentials
or APK outputs. Cache misses and cold runners must still work; the cache is not
a replacement for dependency resolution or artifact verification.

`scripts/build-android-apk.py` runs at most **three** fresh
`flutter build apk --release` invocations. It waits **30 seconds**, then
**60 seconds**, only when the failed attempt's final diagnostic log contains a
Gradle GET/HEAD HTTP 429 from an explicitly recognized dependency repository
(Maven Central, Gradle Plugin Portal or Google's Maven host). Each Flutter
invocation may also perform its own internal retry. The CI step has a
12-minute overall deadline, including waits.

Compilation failures, generic plugin-resolution failures, auth failures, 404s
and unrelated service errors are not retried. A successful command exit is
required before packaging; an old APK cannot turn a failed command into success.
Persistent rate limits still fail the job. No mirror, disabled verification,
version downgrade or ignored build failure is used.

Each invocation retains its own `apk-attempt-N.log`, uploaded even on failure as
`android-build-diagnostics` (a CI artifact, not a release asset). The last 1 MiB
of each attempt is inspected for retry classification, so extremely large logs
cannot cause unbounded classifier memory use. A rate-limit line outside that
bounded tail is conservatively not retried.

## Reproduce

From `flutter/`, with the generated Android shell and JNI libraries present:

```sh
python3 ../scripts/build-android-apk.py --log-dir /tmp/android-apk-logs
```

Deterministic tests inject attempt results and a fake sleeper. They cover bounded
retry/exhaustion, wait durations, retained logs, immediate failure for non-429
errors, a compile failure after a rate limit, and large logs:

```sh
python3 -m unittest discover -s scripts -p 'test_build_android_apk.py'
```

A passing real Android CI build validates integration, not a guarantee that an
external repository will never throttle again. Tests simulate 429s locally;
CI does not deliberately send excess traffic to provoke a real rate limit.
