# Android SDK warm-loop comparison

This compares a Struo baseline with a Struo candidate, native Gradle, or both
on the pinned Android binary starter. Its app uses a resource label, a Kotlin
activity, and a Java library. It builds an unsigned APK; it does not run an
emulator.

Each mode gets an independent checkout and persistent local cache. Gradle
uses a warmed Gradle user home, daemon, offline dependency resolution during
trials, and a per-checkout local build cache. Struo carries its own local
action cache. The harness leaves Struo's change tracker at its default unless
`--tracker disabled` is set. There is no network shaping and the untimed
seed isn't a cold-build comparison.

The timer covers the CLI invocation only. Run order alternates for two modes
and rotates in both directions with Gradle. The four measured blocks run in
this order:

1. No-op with all outputs present.
2. Warm restoration after removing only the final APK outside the timer.
3. Resource edit changing the app label each round.
4. Java edit changing a string literal in the library each round.

The harness checks identical edited source bytes across modes, checks the
APK's label with AAPT2, and checks for the changed Java string and Kotlin
activity descriptor in DEX. The two Struo builds must also agree on DEX
bytes. Gradle uses a different resource and DEX pipeline and need not emit
identical bytes; it owns the shared resources in the app rather than in a
separate resource target. These checks validate packaging, not behavior on a
device. p95 is exploratory nearest rank. Keep the maximum and every measured
sample, including slower results.

## Reproduce

Use Java and Kotlin from `mise`, a Linux install of SDK platform 35 and
build-tools 35.0.0, two Struo binaries built with the same profile, and
optionally Gradle 8.14.3. The native fixture selects AGP 8.13.2 and Kotlin
2.5.0. Select the same Kotlin compiler for Struo, for example with
`mise exec kotlin@2.5.0 -- python3`, when comparing against this fixture.
For a native performance comparison, build both Struo revisions
with `mise exec -- cargo build --release --locked -p struo-cli --bin struo`.
Dev-profile results below are diagnostics, not a native performance
baseline. Pass fresh work and results directories and keep the machine
otherwise idle during the run.

```sh
mise exec -- python3 benchmarks/warm-loop/android/run.py \
  --before /path/to/base/struo --before-revision "$BASE" \
  --after /path/to/candidate/struo --after-revision "$CANDIDATE" \
  --fixture-revision "$FIXTURE" --sdk /path/to/android-sdk \
  --gradle /path/to/gradle-8.14.3/bin/gradle --gradle-home /path/to/gradle-home \
  --work /path/to/new-work --results /path/to/new-results --pairs 20
```

Omit `--after` and `--after-revision` to compare the baseline directly with
Gradle. The timer uses Linux pidfd completion, so Python's timed wait does
not round short commands up to its polling interval.

## Native and build-system references

- [Gradle 8.14.3 `ExecuteActionsTaskExecuter`](https://github.com/gradle/gradle/blob/v8.14.3/subprojects/core/src/main/java/org/gradle/api/internal/tasks/execution/ExecuteActionsTaskExecuter.java)
  sends task work to the execution engine, with an explicit forced-full-run
  reason when needed. [`SkipUpToDateStep`](https://github.com/gradle/gradle/blob/v8.14.3/platforms/core-execution/execution/src/main/java/org/gradle/internal/execution/steps/SkipUpToDateStep.java)
  skips work only when change tracking finds no rebuild reason, reusing the
  prior execution's recorded outputs.
- [AGP `DexArchiveBuilderTask`](https://android.googlesource.com/platform/tools/base/+/b42612960a569604e7badc9c5ba7575d50121ee8/build-system/gradle-core/src/main/java/com/android/build/gradle/internal/tasks/DexArchiveBuilderTask.kt)
  declares incremental classpath inputs by scope. It converts changed classes
  or JARs before a later merge and gates incremental execution on matching
  bucket configuration. This is an upstream source reference, not the source
  revision of the benchmark's AGP 8.12.3 release.
- [Buck2 Android binary rules](https://github.com/facebook/buck2/blob/0f967e6b3c0086d8fcfc9a7da2589bc4380d2428/prelude/android/android_binary.bzl)
  pre-dex suitable packaging dependencies before merge and retain a whole
  program path when pre-dexing is incompatible with processing options.
- [Bazel rules_android](https://github.com/bazelbuild/rules_android/blob/5a9ce609145d73cf058c651e2b67b1492636a4f1/rules/android_binary/impl.bzl)
  resolve AAPT2 through a toolchain, then pass the processed resource provider
  into Android Java compilation. Resource and code work have separate inputs.

Neither native split DEX approach justifies caching every JAR solely by its
own bytes: desugaring, classpath, merge and option changes need explicit
invalidation. This comparison does not change DEX granularity.

## Output setup round, 2026-11-29

20 observations per cell on a 16-CPU, 8 GiB Linux orb. These are dev-profile
Struo binaries (`CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_DEV_INCREMENTAL=false`),
not release builds. The tracker was disabled here and in the rejected
adapter experiment. Values are median / exploratory p95, in seconds.

| Scenario | Struo before | Struo after | Gradle |
| --- | ---: | ---: | ---: |
| No-op | 1.718 / 2.021 | 1.568 / 1.920 | 0.665 / 0.967 |
| Restore missing APK | 1.416 / 1.467 | 1.366 / 1.467 | 0.515 / 0.565 |
| Resource label edit | 8.657 / 9.285 | 8.681 / 9.486 | 0.565 / 0.615 |
| Java literal edit | 7.630 / 8.083 | 7.680 / 8.233 | 0.565 / 0.615 |

No-op and restore medians fell by 8.8% and 3.6%. Both edit medians and tails
were slightly slower; this run does not establish the cause of the small
differences. Gradle won every scenario. Its daemon and incremental compiler
and dexing behavior were left enabled. Gradle's packaged D8 is not the SDK
D8 used by Struo and emitted warnings about rewriting Kotlin metadata during
the preliminary build; both APKs passed the stated packaging checks. The
timings include process exit detection from Python's timed subprocess wait.

All 240 trials and three seeds succeeded. The 405 raw files were compared
byte-for-byte to the archived files. [Metadata](results/setup/meta.json),
[samples](results/setup/samples.jsonl), [summary](results/setup/summary.json),
[raw logs](results/setup/raw.tar.gz), and the [candidate patch](results/setup/candidate.patch.gz)
pin the exact measured source and executable bytes. The code was later rebased
without Android changes. Google SDK platform 35 r02 and build-tools 35.0.0
archives were checked against repository SHA-1 values
`0bb560a90a7a2cbd0dd8348224d518b638fe7949` and
`2cfaa0bbb2336e9ec18ed3ecea84fa2e2af607bc`; the Gradle archive's SHA-256 is
`bd71102213493060956ec229d946beee57158dbd89d0e62b91bca0fa2c5f3531`.

The first review found that cold remote executors such as E2B reject inline
filesystem setup. The candidate retains staged directory setup for remote
execution; a second review found no blocker after tracing that path and the
local restore path. The remote declaration regression failed before the
fallback and passed after it. No live E2B worker was run.

The [initial process trace](results/setup/current-noop.execve.gz) shows version
probes and repeated JVM startup. On a resource edit, Gradle's Kotlin compile
and DEX tasks stayed up-to-date. Struo ran both; in the candidate resource
edit traces, D8 and Kotlin are the largest commands. The [adapter fingerprint
control](results/setup/edit-adapter-fingerprints.json) isolates one further
cause: only the aggregate prior-action dependency changed for an unchanged
Java adapter. Narrowing that dependency requires declaring the actual files
read, not just switching off the ordering flag.

## Rejected adapter experiment, 2026-11-29

The candidate removed aggregate prior-action dependencies from the two
generated Java adapter compiles. This is not a shipped optimization: a
PATH-selected `javac` wrapper can read prior outputs not declared by the
adapter. A follow-up launcher check could not prove isolation either, since
even a stock JDK launcher loads libraries outside the launcher file. Only
the unguarded candidate was measured.

20 observations per cell, with the same fixture, tools and profile as the
output setup round. Values are median / exploratory p95, in seconds.

| Scenario | Struo before | Rejected candidate | Gradle |
| --- | ---: | ---: | ---: |
| No-op | 1.266 / 1.316 | 1.266 / 1.316 | 0.465 / 0.514 |
| Restore missing APK | 1.266 / 1.316 | 1.266 / 1.316 | 0.515 / 0.515 |
| Resource label edit | 8.231 / 8.987 | 7.555 / 8.183 | 0.464 / 0.565 |
| Java literal edit | 6.931 / 7.581 | 6.856 / 7.580 | 0.464 / 1.066 |

The resource edit median fell by 8.2%, but warm timings were effectively
unchanged and the candidate's worst Java edit rose from 7.738 to 8.435
seconds. Gradle won all four comparisons. See the exact
[metadata](results/rejected-adapter/meta.json),
[samples](results/rejected-adapter/samples.jsonl),
[summary](results/rejected-adapter/summary.json),
[raw logs](results/rejected-adapter/raw.tar.gz),
[measured patch](results/rejected-adapter/candidate.patch.gz), and
[unmeasured guard patch](results/rejected-adapter/rejected-guard.patch.gz).

## Rejected AAR directory-creation experiment, 2026-11-29

This candidate retained the staging reset, archive arguments, copy order and
provider-bound setup. It omitted only the redundant local directory creation:
copy misses and cache restores can both create the parent. It was not shipped
because the dev-profile diagnostic found no warm improvement. An earlier,
unmeasured approach dropped the staging reset and changed archive arguments;
review rejected that approach because it could follow stale staging symlinks
and break custom `jar` wrappers.

20 observations per cell, dev profile with the tracker disabled. Values are
median / exploratory p95, in seconds. These are not release comparisons.

| Scenario | Struo before | Rejected candidate | Gradle |
| --- | ---: | ---: | ---: |
| No-op | 1.316 / 1.467 | 1.316 / 1.467 | 0.490 / 0.515 |
| Restore missing APK | 1.266 / 1.316 | 1.266 / 1.316 | 0.465 / 0.515 |
| Resource label edit | 9.286 / 11.198 | 9.437 / 11.044 | 0.515 / 0.615 |
| Java literal edit | 7.882 / 8.886 | 7.956 / 9.040 | 0.515 / 0.565 |

All 240 measured builds plus three seeds passed the APK checks. In a separate
untimed control, a real SDK build recovered from a regular file at the staging
root. After forgetting just the archive action, all three staging copies hit
the cache and the rebuilt archive matched the previous bytes. [Validation
output](results/aar-mkdir/staging-reset-validation.txt),
[metadata](results/aar-mkdir/meta.json), [samples](results/aar-mkdir/samples.jsonl),
[summary](results/aar-mkdir/summary.json), [raw logs](results/aar-mkdir/raw.tar.gz),
and the [measured patch](results/aar-mkdir/candidate.patch.gz) are retained.

## Release baseline with cross-run Gradle cache, 2026-11-29

The Struo binary is the exact optimized Linux x86-64 release verification
build from `3944091b345d977f61d31f628f0a245d58c8977b`, built with
`mise exec -- env CARGO_TARGET_DIR=/tmp/struo-release-verify cargo build --release -p struo-cli -j 1`.
Its transferred SHA-256 was verified before use. This is not a distributed
release. The experiment used the same unsigned APK, SDK and Gradle versions
as the diagnostics, with Struo's tracker left at its default and pidfd timing.
Use the recorded fixture SHA and the baseline-only command above to rerun;
the archived harness patch applies to `3944091b`, with the Gradle fixture
from that revision.

20 observations per cell, median / exploratory p95 seconds:

| Scenario | Struo release | Gradle, cross-run task cache |
| --- | ---: | ---: |
| No-op | 1.054 / 1.083 | 0.435 / 0.470 |
| Restore missing APK | 1.056 / 1.121 | 0.462 / 0.505 |
| Resource label edit | 8.488 / 9.472 | 0.486 / 0.544 |
| Java literal edit | 7.082 / 7.348 | 0.448 / 0.487 |

All 160 measured builds and two seeds passed the APK checks. Gradle restored
`compileDebugJavaWithJavac` from its previous runs' cache on all 20 Java
edits. These edit timings describe a cross-run cache-warm control, not native
incremental compilation on unseen edits. The first smoke build also exposed
two Struo logs, one for the build and one for the tracker; the full run
retained and distinguished both. No smoke timings are included.

[Metadata](results/release-shared-gradle-cache/meta.json),
[samples](results/release-shared-gradle-cache/samples.jsonl),
[summary](results/release-shared-gradle-cache/summary.json),
[raw logs](results/release-shared-gradle-cache/raw.tar.gz) and the
[executed harness patch](results/release-shared-gradle-cache/release-measured-harness.patch.gz)
are retained separately from the isolated-cache run.

## Release baseline with isolated Gradle cache, 2026-11-29

Same verified release executable, Linux x86-64 orb (AMD EPYC, 16 visible
CPUs, 8 GiB visible RAM), fixture and CLI commands as the preceding run.
Gradle uses four workers and an initially empty checkout-local task-output
cache, while keeping its warm daemon and dependency cache. Struo uses its
default resource budget and an independent checkout and action cache.
20 observations per cell, median / exploratory p95 seconds. The ratio is
the median of the 20 per-round Struo/Gradle ratios.

| Scenario | Struo release | Gradle | Paired ratio |
| --- | ---: | ---: | ---: |
| No-op | 1.041 / 1.118 | 0.431 / 0.457 | 2.40× |
| Restore missing APK | 1.129 / 1.178 | 0.485 / 0.541 | 2.33× |
| Resource label edit | 8.002 / 8.461 | 0.503 / 0.536 | 16.13× |
| Java literal edit | 6.890 / 7.278 | 0.492 / 0.519 | 14.36× |

All 160 measured builds and both seeds passed. No Gradle edit reported a task
output-cache hit, and the library Java compile ran on every Java edit. The
first resource edit reran Gradle resource processing but left its Kotlin and
DEX tasks up to date. Struo ran Kotlin for 2.030 s and D8 for 3.167 s in that
trial, even though its DEX hashes were unchanged across all 20 resource edits.
This pinpoints work to investigate, not a safe reason to relax dependencies
or proof that every resource edit leaves bytecode unchanged.

[Metadata](results/release-isolated/meta.json),
[samples](results/release-isolated/samples.jsonl),
[summary](results/release-isolated/summary.json),
[raw logs](results/release-isolated/raw.tar.gz) and the
[executed harness patch](results/release-isolated/release-isolated-harness.patch.gz)
retain exact inputs and outliers. The harness regenerates the summary on a
fresh run; the retained summary also matches a recomputation from samples.

### Resource-edit cache keys

The [release fingerprints](results/release-isolated/resource-edit-fingerprints.json.gz)
join the resource-edit session logs to `struo --format json query evidence
--limit 2000` by action digest. Across 20 rounds, six actions missed every
time: Kotlin compile, D8, two class JARs and two Java source-list adapter
compiles. In all 114 adjacent comparisons, the recorded outputs had identical
digests and the only changed input component was `same-target:prior-actions`.

The aggregate dependency also orders execution and restores earlier outputs.
Dropping it is not a safe fix as-is: a tool override or PATH wrapper can
read earlier outputs beyond those declared by the Android action. The local
input sandbox stages files in a separate directory but does not restrict
absolute reads. This diagnostic does not change cache policy.

## Release rebaseline after immutable prelude reuse, 2026-11-29

Paired default-profile releases from `3944091b` and `5452b869`, with
Gradle's per-checkout output cache initially empty. The latter Struo
revision includes `3c4f19f5` and other mainline changes, so this is a
rebaseline, not an isolated measurement of prelude reuse. The new binary
was built with `mise exec -- cargo build --release --locked -p struo-cli
--bin struo -j 3`. Both binary checksums and full revisions are in the
[metadata](results/release-prelude/meta.json).

20 observations per cell, median / exploratory p95 seconds:

| Scenario | Struo `3944091b` | Struo `5452b869` | Gradle |
| --- | ---: | ---: | ---: |
| No-op | 1.111 / 1.138 | 1.090 / 1.147 | 0.446 / 0.482 |
| Restore missing APK | 1.068 / 1.117 | 1.075 / 1.116 | 0.472 / 0.491 |
| Resource label edit | 7.248 / 7.428 | 7.265 / 7.485 | 0.468 / 0.489 |
| Java literal edit | 6.212 / 6.298 | 6.275 / 6.429 | 0.450 / 0.508 |

All 240 timed builds and three seeds passed the APK checks. The two Struo
revisions agreed on DEX bytes each round. No Gradle edit reported a task
output-cache hit. Resource edits remain the largest gap; the first such
trial on the newer binary still spent 2.034 s in Kotlin and 2.616 s in D8.
The [samples](results/release-prelude/samples.jsonl),
[summary](results/release-prelude/summary.json) and
[407 raw files](results/release-prelude/raw.tar.gz) retain the full run.
