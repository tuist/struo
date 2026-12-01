# Go warm-loop benchmark

This local-cache benchmark compares Struo and the Go toolchain on the vendored
`hey` v0.1.4 checkout at `af177063f85bd935c55f1f2ee59c2898d9654f82`. It measures
steady-state build no-ops, warm executable edits, and native graph discovery
with and without edits. It does not measure cold builds, remote caching,
unvendored module acquisition, cgo, or larger workspaces.

```sh
mise exec -- python3 benchmarks/warm-loop/go/run.py \
  /tmp/sg-run --before /path/to/before/struo --after /path/to/after/struo \
  --native --runs 20 --trace
```

The harness keeps independent live checkouts and caches for each mode and for
discovery versus builds. It seeds them outside the timed samples, then varies
execution order each round. Both build commands use a vendored, CGO-disabled
Go 1.27.3 build with `-trimpath` and `-buildvcs=false`. Every timed edit replaces
the same CLI error string with the same unique value in each checkout. The
harness runs each built executable outside the timer to check that exact value.
Discovery compares both Struo and native Go output with their validated seeds.
The Go package-listing control is `go list -e -deps -test` with the same JSON
fields as the published Struo resolver; it does not construct a Struo target
graph. The optional descendant exec traces run after all timed samples and do
not show work done inside an already-running watcher. p95 is exploratory nearest-rank;
all measured samples, including outliers, contribute to the statistics.

## Published-main control, 2026-11-29

Struo source: `1ebb59e1a8509fe82a8d579e8994cb0722eec5d3`, built with local
Rust 1.99.0, `CARGO_PROFILE_RELEASE_LTO=false`,
`CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16`, and `CARGO_INCREMENTAL=0`.
Linux x86-64 orb, 16 CPUs and 8 GiB RAM; change tracker enabled; no remote cache.
Each cell contains 20 successful untraced runs from one interleaved control.
These historical wall times include Python's exponential child-wait polling
because the timed subprocess had a timeout. The coarse plateaus in the raw
samples show this especially for short commands. The current harness waits
without polling; don't use the historical numbers for parity or speedup claims.

| Scenario | Struo median / p95 | Native Go median / p95 |
| --- | ---: | ---: |
| Build no-op | 15.6 / 31.6 ms | 63.9 / 64.1 ms |
| Warm executable edit | 514.7 / 514.7 ms | 264.4 / 314.5 ms |
| Unchanged discovery | 214.1 / 214.2 ms | 31.9 / 32.0 ms |
| Discovery after an edit | 214.2 / 264.5 ms | 32.0 / 64.2 ms |

The unchanged Struo build trace starts no Go subprocesses and its session log
records a build-receipt hit. Both discovery traces run `go env`, `go list -m`,
and `go list -e -deps -test`. The warm build trace runs these discovery probes,
`go version`, a second `go env`, `go build`, and a Go telemetry subprocess.
The action's isolated environment can cause Go to start its telemetry subprocess
more often than the native command. That is part of end-to-end build time, not
resolver time. This control predates the incoming Go resolver and runtime
changes and does not measure their effects.

Sources consulted: Go 1.27.3's `cmd/go/internal/work` [`buildActionID` and
`linkActionID`](https://github.com/golang/go/blob/go1.27.3/src/cmd/go/internal/work/exec.go)
hash source, tool/configuration and dependency identities separately for compile
and link. [`useCache`](https://github.com/golang/go/blob/go1.27.3/src/cmd/go/internal/work/buildid.go)
also recognizes the embedded identity in an existing executable. Struo's
baseline already keeps `GOCACHE`, so a new incremental store is not an answer to
the measured discovery overhead. At rules_go
`77c0c68e5b79a571534a574e1b72af73e3ae0382`,
[`emit_archive`](https://github.com/bazel-contrib/rules_go/blob/77c0c68e5b79a571534a574e1b72af73e3ae0382/go/private/actions/archive.bzl)
declares separate compiler-export and link archives, with distinct dependency
inputs; [`compilepkg`](https://github.com/bazel-contrib/rules_go/blob/77c0c68e5b79a571534a574e1b72af73e3ae0382/go/tools/builders/compilepkg.go)
generates import and embed configuration before invoking the compiler. That
design is useful for examining action granularity, not a drop-in replacement
for native package resolution or its safety checks.

See [metadata](published-main/meta.json), [summary](published-main/summary.json),
[raw timings](published-main/samples.jsonl), and the
[raw archive](published-main/evidence.tar.gz) for the successful commands,
stdout, stderr, process traces, and per-invocation Struo logs. The archive
includes `SHA256SUMS` for checking the extracted evidence.

## Rejected trial: combine the Go version and environment probes

Before: Struo `04f309f4836a599325cc924bf2b306d97687a413`. After: that same
revision plus `candidate.patch` in the raw evidence archive. Both use
the build flags above. This run used the corrected blocking wait and normal
info logging. Every cell has 20 timed runs, interleaved across all three
modes, plus one untimed trace. All paired source hashes and all 120 timed
executable checks matched.

| Scenario | Before median / p95 | Trial median / p95 | Native Go median / p95 |
| --- | ---: | ---: | ---: |
| Build no-op | 14.2 / 15.3 ms | 15.3 / 18.0 ms | 33.3 / 35.8 ms |
| Warm executable edit | 482.9 / 525.2 ms | 470.7 / 529.5 ms | 239.5 / 330.1 ms |
| Unchanged discovery | 161.6 / 171.4 ms | 164.8 / 194.7 ms | 22.2 / 27.1 ms |
| Discovery after an edit | 177.1 / 193.3 ms | 177.0 / 196.8 ms | 23.0 / 26.4 ms |

The trial removed one of seven Go driver launches in the warm-edit trace.
All three build traces used the same Go executable and matching build flags.
The matched median warm-edit delta was only −4.1 ms versus the baseline and
+202.2 ms versus native Go. The trial's p95 was worse than the baseline's.
The patch did not change discovery or the no-op
receipt path; their differences are observed variation, not attributed gains
or regressions.

Do not ship the trial. The focused prelude regression failed before and 67
Go-filtered prelude tests passed with the patch, but adversarial review found
two compatibility problems. A driver found on PATH may be a wrapper and can
reject the expanded `go env` probe or expose identity only via its `version`
banner. Stock Go also allows unknown `GOFLAGS` with `go env` and rejects them
with `go version`; the direct Go 1.27.3 control confirmed status 0 versus 1.
The product patch was removed. The incoming Go resolver and toolchain snapshot
are not part of either executable.

See [metadata](combined-probe-trial/meta.json), [summary](combined-probe-trial/summary.json),
[all trial samples](combined-probe-trial/samples.jsonl), and the
[raw evidence archive](combined-probe-trial/evidence.tar.gz).

## Published shared-runtime baseline

Same pinned `hey` fixture and release build flags, 20 matched samples per
cell. Before is `04f309f4836a599325cc924bf2b306d97687a413`; after is the
published shared baseline `3944091b345d977f61d31f628f0a245d58c8977b`.
Neither includes the separate Go resolver rewrite. Build and discovery both
passed the same behavior and graph checks as the rejected trial.

| Scenario | Before median / p95 | Shared baseline median / p95 | Native Go median / p95 |
| --- | ---: | ---: | ---: |
| Build no-op | 13.4 / 15.1 ms | 14.1 / 14.4 ms | 34.6 / 39.4 ms |
| Warm executable edit | 460.4 / 484.3 ms | 469.9 / 537.3 ms | 244.1 / 268.2 ms |
| Unchanged discovery | 176.8 / 181.9 ms | 181.0 / 187.7 ms | 23.1 / 27.4 ms |
| Discovery after an edit | 165.7 / 173.1 ms | 169.0 / 176.9 ms | 21.3 / 22.7 ms |

The shared changes did not close the measured Go warm-edit or discovery gaps
on this fixture. Both Struo builds beat native Go on the no-op median. This
experiment compares complete binaries rather than isolating a runtime change.
See [metadata](shared-baseline/meta.json), [summary](shared-baseline/summary.json),
[all samples](shared-baseline/samples.jsonl), and the
[raw evidence archive](shared-baseline/evidence.tar.gz).

## Rejected trial: avoid duplicate discovery decoding

Before: `e84417df1e048c61c70fbbe1fa73551ab85c71fe`. After: the same revision
plus `candidate.patch` in the raw archive. These are optimized release builds
with the flags above. Each cell has 20 matched timed observations.

| Scenario | Before median / p95 | Trial median / p95 | Native Go median / p95 |
| --- | ---: | ---: | ---: |
| Build no-op | 12.2 / 12.9 ms | 12.8 / 13.8 ms | 30.0 / 33.6 ms |
| Warm executable edit | 421.1 / 490.1 ms | 424.8 / 457.6 ms | 222.4 / 258.8 ms |
| Unchanged discovery | 176.2 / 184.6 ms | 176.6 / 187.4 ms | 21.5 / 24.4 ms |
| Discovery after an edit | 173.0 / 181.9 ms | 175.9 / 197.5 ms | 22.7 / 26.8 ms |

The focused test confirmed two package-stream decodes and nested-root calls
before the patch and one each after it. All 75 filtered prelude tests passed
with the patch. Adversarial review found no correctness blockers and verified
that the old per-run glob memo already avoids a second filesystem walk. The
alias-shaping path keeps its second decode. No Go probes or checks were removed.

Neither discovery case improved: the matched median deltas were +2.1 ms
unchanged and +2.3 ms after an edit. The product patch was removed. The separate
Go resolver rewrite was not in these binaries. See [metadata](discovery-reuse-trial/meta.json),
[summary](discovery-reuse-trial/summary.json), [all samples](discovery-reuse-trial/samples.jsonl),
and [raw evidence](discovery-reuse-trial/evidence.tar.gz).

## Published baseline with immutable prelude reuse

Twenty matched runs per cell on the same fixture and optimized release flags.
Before: `e84417df1e048c61c70fbbe1fa73551ab85c71fe`. After:
`5452b869e25d2c044d6decf466908031d3797c8e`, which includes immutable built-in
prelude reuse (`3c4f19f5`). This compares published source revisions; it does
not isolate that commit from other intervening changes.

| Scenario | Before median / p95 | Updated baseline median / p95 | Native Go median / p95 |
| --- | ---: | ---: | ---: |
| Build no-op | 12.6 / 13.1 ms | 13.7 / 14.2 ms | 30.6 / 31.9 ms |
| Warm executable edit | 430.2 / 444.0 ms | 431.1 / 442.0 ms | 220.0 / 225.3 ms |
| Unchanged discovery | 167.8 / 171.3 ms | 171.8 / 176.5 ms | 20.4 / 23.2 ms |
| Discovery after an edit | 179.1 / 219.8 ms | 180.3 / 224.2 ms | 21.6 / 35.1 ms |

The updated baseline did not improve median build or discovery wall time in
this fixture. The post-change traces still show three Go driver launches in
discovery and seven on a warm edit. The separate Go resolver rewrite is not in
either binary. See [metadata](prelude-reuse-baseline/meta.json),
[summary](prelude-reuse-baseline/summary.json), [samples](prelude-reuse-baseline/samples.jsonl),
and [raw evidence](prelude-reuse-baseline/evidence.tar.gz).

## Published graph-owned Go resolver baseline

Twenty paired samples per cell from optimized release binaries, before
`5452b869e25d2c044d6decf466908031d3797c8e` and after
`667fb3c5a03e3dbc88f11ef3194fa9ccc215561d`. Reproduce with `--deferred after`.
This option applies the same fixture overlay to all three modes: `go 1.14`
instead of `go 1.13`, plus `## explicit` on both declared vendor modules. This
keeps the new version-aware resolver offline without changing source, vendor
package files, or dependency versions. It settles the deferred discovery graph
with `struo build go` and `struo test` outside the timed loop. Each successful
query must match its own seed graph; the two Struo revisions intentionally
expose different graph records. Every timed build must emit an executable that
prints the exact expected message for its edit or no-op.

| Scenario | Before median / p95 | Published resolver median / p95 | Native Go median / p95 |
| --- | ---: | ---: | ---: |
| Build no-op | 11.8 / 12.1 ms | 60.7 / 61.2 ms | 27.2 / 28.1 ms |
| Warm executable edit | 411.4 / 422.9 ms | 691.9 / 711.0 ms | 207.7 / 215.5 ms |
| Unchanged discovery | 152.5 / 157.1 ms | 372.0 / 376.8 ms | 19.5 / 23.0 ms |
| Read-only query after an edit | 152.6 / 156.0 ms | 335.2 / 337.9 ms (diagnostic) | 19.8 / 21.5 ms |

The published resolver's after-edit query returns the expected structured
`deferred_graph_incomplete` diagnostic, not a refreshed graph. Its timings
are not comparable as successful discovery. Refreshing as part of a build is
included in the warm-edit row. The new resolver launches no Go subprocesses
in the traced no-op and query cases. Its warm-edit trace launches five package
list probes and one build, each with a telemetry child. A separate untimed
`strace -f` of the stale query counted 19,217 calls referencing Go SDK paths
out of 25,116 calls in the `newfstatat,statx,openat,getdents64` trace, mostly
under `src` and `test`. This points to SDK observation costs as a profiling
lead; it does not show how much wall time a safe change would save.

See [metadata](graph-owned-resolver-baseline/meta.json),
[summary](graph-owned-resolver-baseline/summary.json),
[samples](graph-owned-resolver-baseline/samples.jsonl), and
[raw evidence](graph-owned-resolver-baseline/evidence.tar.gz).

## Vendored dependency probe convergence

Twenty paired optimized-release runs on `d3bfe6dcffc47579b4c4a92bcd7d1021345f8ef6`
before and after only the vendored Go probe change. Run the harness with
`--deferred before --deferred after --compare-public-graph --native --runs 20 --trace`.
The seed graphs agree except for internal package probe records; repeated queries
still check the complete graph against their own seed. Each build runs the
executable and checks its exact output. Go 1.27.3, same pinned vendor overlay.

| Scenario | Before median / p95 | After median / p95 | Native Go median / p95 |
| --- | ---: | ---: | ---: |
| Build no-op | 61.4 / 63.4 ms | 61.6 / 63.6 ms | 30.7 / 35.3 ms |
| Warm executable edit | 725.0 / 742.9 ms | 678.6 / 696.3 ms | 218.5 / 226.5 ms |
| Settled discovery | 381.3 / 385.4 ms | 382.4 / 385.7 ms | 22.9 / 24.5 ms |
| Read-only query after an edit | 346.3 / 350.0 ms | 345.2 / 348.9 ms | 22.8 / 24.0 ms |

Warm edits launch three package lists rather than five, with a 6.4% lower
median. The no-op and settled discovery medians were slightly slower. Both
Struo variants return `deferred_graph_incomplete` after an edit, so the last
row does not compare successful discovery. The change does not reach native
parity and does not alter readonly module acquisition.

See [metadata](vendored-probe-convergence/meta.json),
[summary](vendored-probe-convergence/summary.json),
[samples](vendored-probe-convergence/samples.jsonl), and
[raw evidence](vendored-probe-convergence/evidence.tar.gz).

## Rejected trial: suppress Go telemetry sidecars

Same-base optimized release pair at `e54b6bfe959a1167157bc88d9ef8ddcc71843e7d`,
with `candidate.patch` for the trial binary. Twenty paired runs per cell,
with `--deferred before --deferred after --native --runs 20 --trace`.
Both sides prime their separate caches before timing.

| Scenario | Before median / p95 | Trial median / p95 | Native Go median / p95 |
| --- | ---: | ---: | ---: |
| Build no-op | 18.9 / 19.6 ms | 19.3 / 20.2 ms | 32.0 / 33.8 ms |
| Warm executable edit | 602.8 / 617.2 ms | 599.2 / 608.6 ms | 209.6 / 214.6 ms |
| Settled discovery | 329.7 / 333.3 ms | 331.0 / 334.1 ms | 19.4 / 20.5 ms |
| Read-only query after an edit | 292.8 / 296.8 ms | 292.7 / 294.7 ms | 19.1 / 20.1 ms |

Both Struo variants return the expected stale-graph diagnostic in the last
row. The trial eliminated all four traced warm-edit telemetry launches, but
the median gain was only 0.6%. No-op and settled query were slightly slower.
The focused red/green regression exercised the default action environment.

Do not ship: Go 1.27.3's telemetry implementation treats
`GO_TELEMETRY_CHILD=2` as a descendant marker and skips `telemetry.Start`.
Go passes the marker to delegated tools, so review found that the trial
could suppress crash reporting in a custom driver or `-toolexec` wrapper.
The product patch was removed. See [metadata](telemetry-sidecar-trial/meta.json),
[summary](telemetry-sidecar-trial/summary.json), [samples](telemetry-sidecar-trial/samples.jsonl),
and [raw evidence](telemetry-sidecar-trial/evidence.tar.gz).

## Published baseline with selective prelude loading

Before: `e54b6bfe959a1167157bc88d9ef8ddcc71843e7d`. After:
`1acf1903a3bf8775c3a5dcf4903a24586e94e6af`, which includes the embedded export
index (`b1172ab5`) and selective loading of built-in resolver modules
(`75b72043`). These are whole-revision measurements, not an attribution to
either commit. Both are optimized release builds with the flags above, without
the telemetry trial or the separate local host-tree patch. The run used
`--deferred before --deferred after --native --runs 20 --trace`.

| Scenario | Before median / p95 | Updated median / p95 | Native Go median / p95 | Updated wins vs before / Go |
| --- | ---: | ---: | ---: | ---: |
| Build no-op | 20.8 / 24.5 ms | 21.3 / 22.8 ms | 35.4 / 37.8 ms | 8 / 20 |
| Warm executable edit | 748.6 / 800.5 ms | 520.7 / 608.1 ms | 263.0 / 318.2 ms | 20 / 0 |
| Settled discovery | 351.3 / 381.5 ms | 173.0 / 187.6 ms | 23.2 / 25.0 ms | 20 / n/a |
| Read-only query after an edit | 309.8 / 315.0 ms | 133.4 / 137.6 ms | 21.6 / 23.5 ms | 20 / n/a |

Each wins count is out of 20 matched runs. In discovery, native Go reports
the package graph; Struo returns a settled target graph or, after an edit,
reports `deferred_graph_incomplete`. Native discovery timings are reference
points, not same-operation comparisons. A Struo no-op uses its build receipt;
native Go starts the driver and probes tool versions. Both Struo binaries
still launch three package lists and one build during a warm edit, and
neither launches Go during the traced settled query.

Separate, untimed filesystem traces on the updated binary used
`strace --seccomp-bpf -f -ttt -T` with `execve`, `execveat`, `exit_group`,
`newfstatat`, `statx`, `openat`, and `getdents64`. The settled query matched the
seed graph and showed 38,308 trace lines naming paths under the Go SDK root,
all on Struo's main thread (29,552 in `src`, 8,332 in `test`). The verified warm
edit showed 19,173 such lines on Struo's main thread. These are line counts, not
untraced time attribution. No SDK identity checks were relaxed. Batching the
build-only lists remains a candidate only if it preserves each target's
package closure and doesn't impose whole-workspace dependency work or
unrelated package errors on a narrow build.

See [metadata](selective-prelude-baseline/meta.json),
[summary](selective-prelude-baseline/summary.json),
[all paired samples](selective-prelude-baseline/samples.jsonl), and the
[raw evidence](selective-prelude-baseline/evidence.tar.gz), including
the filesystem traces and verified executable output.

## Settled query phase profile and package-list pilot

Ten instrumented, untraced settled queries on optimized release
`02080483`, using the same pinned vendored fixture, all returned the seed
graph. Median wall time was 166.7 ms. Two independent host-tree validation
passes accounted for 61.2 ms; the paired remainder was 105.7 ms. The table
reports phase medians, which need not add to the median total.

| Phase outside tree validation | Median |
| --- | ---: |
| Native invocation discovery | 13.5 ms |
| Seed loading validation | 1.2 ms |
| Analysis engine initialization | 15.2 ms |
| Seed graph resolution, excluding tree validation | 59.8 ms |
| Replay decoding and key verification | 1.2 ms |
| Replay source and loading validation | 2.9 ms |
| Replay host validation, excluding tree validation | 3.0 ms |
| Replay graph validation | 0.7 ms |
| Outside timing spans | 8.2 ms |

A separate native Go 1.27.3 pilot compared the three list shapes with a
single non-test `go list -e -deps -json=… ./...`, requesting Go's `Deps`
field. On ten rotated rounds each, the three individual medians summed to
66.2 ms, versus 24.3 ms for the union. In both the original fixture and a
variant with an unrelated missing import, projecting the union onto Go's
reported transitive dependency names matched both narrow package streams
as maps by import path after normalizing `DepOnly`, not as ordered streams.
The sum of medians is not a measured Struo speedup.

A separate synthetic differential checked full requested Go records against
a two-main, one-library vendored module. Ordinary and tagged builds matched
after projection (32 records each); a separate `-test` union matched the
134-record narrow test closure when given the expected internal, external,
and test-binary roots. The non-test union does not supply those test variants.
These are fixture checks, not a proof of equivalent Struo graphs.

Two counterexamples rule out using the union unconditionally. A missing
import shared by both mains reports `a/main.go:2:8` in the union even when
the selected build is `b`, whose narrow probe reports `b/main.go:2:8`.
Struo surfaces that position. In automatic PGO mode, the union names a
dependency `example.test/p/lib [example.test/p/a]` that the narrow list names
`example.test/p/lib`. The empty `default.pgo` triggers Go's package-list
behavior; it is not a valid build profile. The candidate also has no bounded
handoff: the scheduler rejects a metadata file over 16 MiB before Starlark
can filter or fall back. Neither measured fixture hits that limit, but emitting
transitive dependency names for every package can grow quadratically.
Keep the existing narrow probes unless an alternative preserves diagnostics,
package identities and output admission. No Go resolver change was made.

See the [phase medians](query-phase-profile/phases.json),
[native pilot samples](query-phase-profile/native-list-pilot.json), and
[raw timing evidence](query-phase-profile/evidence.tar.gz). The
[differential checker](query-phase-profile/check_package_lists.py) takes a
fresh output directory and runs under `mise exec -- python3`. The
[differential evidence](query-phase-profile/package-list-differential.tar.gz)
contains the exact argv, stdout, stderr, and checksums for every probe.

### Why the three package lists do not all overlap

Process traces on the same pinned `hey` fixture show distinct schedules:

| Command | Observed package-list order |
| --- | --- |
| `struo build go_hey` | Seed, root probe, then `requester` probe |
| `struo build go` | Seed, then root and `requester` probes overlapping |
| `struo --cpu-limit 1 build go` | Seed, then one narrow probe at a time |

The seed discovers the main-module packages from `./...` and creates their
probe targets. For a named build, the root probe discovers the transitive
edge to `requester`; the latter cannot be queued as selected work until
then. In the aggregate build both packages are selected after the seed, so
the existing scheduler can admit both probes. Changing the optimization
benchmark to build the aggregate would change the workload. Launching extra
probes speculatively for named builds would change which packages are read
and can surface errors outside the selected closure.

The overlapping probes started about 1.2 ms apart under `strace`; neither
attempted a Go build-cache lock. Go's subsequent build took and released a
shared `trim.txt` lock. These traces establish order and observed lock use,
not untraced wall time or absence of contention on all toolchains. The
one-CPU run preserved the build result while removing the overlap. Attempts
with 384 MiB and 640 MiB were refused by workspace or graph loading before
the probes ran, so they do not measure action-level memory serialization.
The probe actions still use the normal action memory admission path. No new
Rust mechanism is needed for independent probe actions.

### Seed-resolution breakdown and paired control

On `02080483` and pinned Go 1.27.3, 20 rotated rounds compared the previous
timing binary, the same product code with added seed timers, and native Go.
Both Struo binaries used the same optimized release settings. This compares
instrumentation overhead and gives a native reference, not a product gain.

| Scenario | Previous timers median / p95 | Detailed timers median / p95 | Native Go median / p95 |
| --- | ---: | ---: | ---: |
| Warm no-op build | 18.5 / 19.0 ms | 18.6 / 19.0 ms | 32.7 / 33.5 ms |
| Warm edit build | 446.6 / 451.8 ms | 448.7 / 454.0 ms | 219.2 / 224.8 ms |
| Settled discovery | 166.2 / 170.5 ms | 166.8 / 170.5 ms | 22.0 / 23.2 ms |
| Discovery after edit | 130.4 / 132.0 ms | 129.7 / 132.3 ms | 22.5 / 23.4 ms |

The p95 values are exploratory nearest-rank estimates. Native discovery
lists packages rather than returning a Struo graph. After an edit Struo
intentionally reports an incomplete deferred graph. The harness checked
both Struo graphs, the structured incomplete diagnostic, and the behavior
of the binaries after edits.

The detailed run's settled seed resolution took 59.2 ms median excluding
tree validation. The Starlark resolver callback accounted for 40.1 ms of
that time, after subtracting 30.9 ms of tree validation. Parsing took 3.3 ms
and module evaluation 7.0 ms; source assembly took 0.6 ms, context setup
0.4 ms, and result conversion under 0.1 ms. The remaining seed work took
7.7 ms; the timers do not split it further. These are medians of component
samples, so the numbers need not sum exactly. The largest unresolved cost
is inside the resolver callback, not Starlark parsing or module loading.

See the [timings](query-phase-profile/seed-followup-timings.json),
[phase and process samples](query-phase-profile/seed-followup-phases.json),
and [raw evidence](query-phase-profile/seed-followup-evidence.tar.gz),
including both instrumentation patches as one diff, process traces, failed
memory controls, and harness output.

### Remeasured on main with the Linux host-command wait change

An optimized release build of `d03b6cc5` (including `7cdfaf96`) and native
Go 1.27.3 used the same pinned `hey` fixture and vendor overlay for 20
rotated pairs, plus one traced pair per scenario outside the timings.

| Scenario | Struo median / p95 | Native Go median / p95 |
| --- | ---: | ---: |
| Warm no-op build | 20.6 / 25.1 ms | 38.1 / 41.2 ms |
| Warm edit build | 503.8 / 513.2 ms | 249.8 / 265.0 ms |
| Settled discovery | 180.1 / 185.1 ms | 24.7 / 26.9 ms |
| Discovery after edit | 141.3 / 143.8 ms | 25.6 / 27.0 ms |

The p95 estimates are exploratory. The discovery rows compare different
outputs as above. Both tools were slower than in the earlier run; this
is a current baseline, not an isolated estimate of the Linux wait change.
See the [timings](query-phase-profile/latest-main-timings.json) and
[raw evidence](query-phase-profile/latest-main-evidence.tar.gz).

### Settled configuration probes read the driver without launching it

On the same `d03b6cc5` release binary and fixture, a settled `query targets`
returned the same graph before and under a path-filtered `strace`. The trace
observed zero Go driver executions, four opens, and 68,656,888 bytes read
from the 17,164,222-byte driver. The prior paired run's traced warm edit also
showed no configuration subprocesses, only build and package-list actions.
This is an I/O count, not a wall-time attribution.

The four reads are consistent with the four warm command-cache lookups:
workspace/CGO, version, toolchain environment, and download policy. Each
lookup validates the executable by hashing its bytes before reusing the
answer. A candidate must preserve executable-change detection and the
pre/post input checks on misses. Eliminating a native subprocess alone does
not address cold versus settled behavior alike. In particular, `cmd/go`
reports `runtime.Version()` via `go env GOVERSION`, while `go version` also
reports the runtime platform and honors its internal test version override.
`rules_go` uses `VERSION` for SDK repository metadata, falling back to the
driver when the file is absent; that does not establish equivalence to
probing Struo's selected executable. No probe or cache behavior was changed.
See the [driver trace and query output](query-phase-profile/settled-driver-reads.tar.gz).

### Skip splitting Go sources without a parent-relative path marker

The pinned `hey` fixture has 73 Go files (1,808,377 bytes) and none contains
`../`. Both scanners can only emit paths starting with that literal marker
after slicing the source or stripping leading slashes. A substring check
avoids splitting the common case without changing source observations,
Go probes, or the scanner behavior on files that can supply a match.

On `d9fadb99`, 20 rotated rounds compared optimized releases with and without
the scan shortcut against Go 1.27.3. The harness checked graph equality,
the expected incomplete query after edits, and the built binaries' behavior.

| Scenario | Before median / p95 | After median / p95 | Native Go median / p95 |
| --- | ---: | ---: | ---: |
| Warm no-op build | 17.35 / 17.81 ms | 17.38 / 17.65 ms | 29.40 / 32.13 ms |
| Warm edit build | 436.2 / 447.3 ms | 433.2 / 442.3 ms | 214.4 / 220.7 ms |
| Settled discovery | 164.6 / 166.0 ms | 160.2 / 163.6 ms | 21.8 / 23.2 ms |
| Discovery after edit | 126.9 / 128.1 ms | 122.8 / 126.0 ms | 20.6 / 23.4 ms |

The p95s are exploratory. Native discovery lists packages, not a Struo
graph. The no-op was effectively unchanged; the benefit is modest and warm
edits remain about twice as slow as native. See the
[summary](relative-path-scan/summary.json) and [raw evidence](relative-path-scan/evidence.tar.gz).

### Linked-vendor correction: paired normal-directory control

On pinned `hey` `af177063` and Go 1.27.3, 20 rotated rounds compared the
pre-correction `efa20811` with the Go-only probe-source change shipped in
`b055f6aa` and native Go. Both optimized Struo binaries in this run also
contained the same local, unshipped host-tree overlay (diff SHA-256
`d07d9192d7295f92209669dd07ac83e5d366e7d429db13e061fd50a03382b44c`);
these are not timings of clean published binaries. The timed fixture uses a
real vendor directory. The linked-directory correctness check is separate.

| Scenario | Before median / p95 | After median / p95 | Native Go median / p95 |
| --- | ---: | ---: | ---: |
| Warm no-op build | 11.6 / 12.0 ms | 10.4 / 10.7 ms | 32.6 / 34.0 ms |
| Warm edit build | 423.8 / 432.6 ms | 423.6 / 431.7 ms | 217.4 / 222.9 ms |
| Settled discovery | 161.9 / 172.7 ms | 158.6 / 165.9 ms | 25.8 / 28.2 ms |
| Discovery after edit | 121.6 / 124.2 ms | 120.6 / 124.8 ms | 25.0 / 26.2 ms |

The p95s are exploratory. Real vendor does not contribute the directory alias
to either binary's inventory, so the timing differences are not credited to
the fix. Warm edits still cost about twice native. Settled discovery returns
a Struo graph rather than a native package list, and after an edit the
deferred graph is intentionally incomplete until build actions run. The
untimed traces still show three `go list` invocations for a warm edit and no
Go driver invocation for a settled query.

See the [summary](linked-vendor/summary.json), [raw samples and traces](linked-vendor/evidence.tar.gz),
and the [discarded partial run](linked-vendor/adapter-timing-enospc.tar.gz),
which exhausted temporary storage and was rerun from scratch. The preceding
clean `e94dabd3` control is retained in [summary](rebaseline-e94dabd3/summary.json)
and [raw evidence](rebaseline-e94dabd3/evidence.tar.gz).

### Clean release profile on `2e89f141`

The same pinned `hey` fixture and Go 1.27.3 ran in 20 rotated pairs against
native Go, without the local host-tree overlay. Times are median / exploratory
p95. Native discovery returns a package list, not a Struo graph.

| Scenario | Struo | Native Go |
| --- | ---: | ---: |
| Warm no-op build | 14.3 / 16.7 ms | 43.5 / 44.9 ms |
| Warm edit build | 526.6 / 551.1 ms | 277.5 / 296.7 ms |
| Settled discovery | 179.9 / 187.0 ms | 29.2 / 32.9 ms |
| Discovery after edit | 130.8 / 135.1 ms | 26.0 / 27.4 ms |

A separate instrumented release returned the same settled graph in 12
queries. After discarding the first two queries, median wall time was
168.6 ms. SDK tree validation was the largest measured component: 65.2 ms
total, with 32.7 ms inside seed resolution and 32.6 ms inside replay. Four
cached host-command input digest checks took 33.4 ms inside seed resolution.
These are nested spans, not additive with the whole seed (93.7 ms) and
replay host validation (35.5 ms). The uninstrumented traces still show no
Go launch on settled discovery, and `go list` for `./...`, `.`, and
`./requester` on a warm edit. Neither profiling nor timing changes product
behavior; no speedup is claimed.

See [paired summary](rebaseline-2e89f141/summary.json), [raw timings and
traces](rebaseline-2e89f141/evidence.tar.gz), and [profile samples,
instrumentation and raw spans](rebaseline-2e89f141/profile.tar.gz).

### Published host-tree baseline on `495c68bc`

This run uses the Linux CLI artifact from [Struo CI run 46578397611](https://github.com/tuist/struo/actions/runs/46578397611)
at `495c68bc8b00bf97219389d409ac7f324f5597cc`, not a local trial binary.
The Linux x86-64 orb exposes 16 AMD EPYC CPUs. The same pinned `hey` fixture
and Go 1.27.3 ran in 20 alternating pairs with `--native --deferred before
--runs 20 --trace`. The harness checked executable behavior, settled graph
output, and the expected stale-graph diagnostic after edits. Numbers are
median / exploratory nearest-rank p95 in milliseconds.

| Scenario | Struo | Native Go |
| --- | ---: | ---: |
| Warm no-op build | 10.3 / 11.1 | 32.6 / 34.0 |
| Warm edit build | 411.7 / 420.7 | 210.6 / 217.0 |
| Settled discovery | 141.6 / 144.4 | 22.4 / 23.3 |
| Discovery after edit | 110.0 / 112.4 | 21.3 / 23.3 |

Separate execution traces show no Go command in either Struo discovery
scenario or in the build no-op. The traced warm edit still runs three
package lists before `go build`; both build paths then compile and link the
root package. Native discovery lists packages rather than producing a Struo
graph. These are baseline observations, not an estimate of the host-tree
change's effect or a measured speedup from a Go change.

See [metadata](rebaseline-495c68bc/meta.json), [summary](rebaseline-495c68bc/summary.json),
and the [raw samples, logs, traces and harness](rebaseline-495c68bc/evidence.tar.gz).

### Discovery phase attribution on `495c68bc`

Two local builds of the same pinned revision used the same release profile
(`LTO=false`, `codegen-units=16`, `debug=0`, incremental off). Both contain
diagnostic timers, not product changes. The detailed build adds timers around
Starlark, host file reads, and workspace globs. Timings are medians from 20
rotated rounds with the same fixture and Go toolchain. The separate `strace`
rounds are not included.

| Scenario | Coarse timers, median / exploratory p95 | Detailed timers | Native Go |
| --- | ---: | ---: | ---: |
| Warm no-op build | 9.4 / 10.0 ms | 9.3 / 10.0 ms | 33.2 / 35.1 ms |
| Warm edit build | 399.3 / 414.5 ms | 401.2 / 417.2 ms | 207.4 / 214.3 ms |
| Settled discovery | 142.5 / 145.5 ms | 142.9 / 144.6 ms | 18.3 / 20.4 ms |
| Discovery after edit | 110.4 / 113.1 ms | 110.2 / 111.0 ms | 19.4 / 22.5 ms |

| Detailed phase | Settled | After edit |
| --- | ---: | ---: |
| SDK tree validation in the resolver | 27.16 ms | 27.01 ms |
| SDK tree validation in replay | 26.79 ms | Not reached |
| Command-input file hashing in the resolver | 28.90 ms | 28.93 ms |
| Starlark resolver parsing and module evaluation | 10.51 ms | 10.45 ms |
| Starlark resolver callback excluding measured host phases | 3.36 ms | 3.35 ms |
| Workspace glob walks in the callback | 0.87 ms | 0.87 ms |
| Host text reads in the callback | 1.34 ms | 1.34 ms |
| Analysis engine setup | 15.35 ms | 15.32 ms |

These spans do not account for every part of the invocation. The callback
remainder includes uninstrumented host operations and timer overhead, not
just Starlark execution. SDK tree validation uses separate observation caches
in seed resolution and replay. Discovery after an edit does not reach replay
host validation. Native Go lists packages and does not produce a Struo graph.

See the [profile evidence](rebaseline-495c68bc/discovery-phase.tar.gz) for the
instrumentation diffs, build logs, phase samples, harness, command traces,
and checksums. The detailed timers reproduce the same graph and edit
diagnostic; these timings do not establish a product speedup.

### Rejected trial: memoize command-input file digests

A prototype tried to skip repeated byte hashing by matching a regular file's
metadata on the opened descriptor. The ordinary-file tests covered same-size
rewrites with restored mtime and symlink retargeting. Those checks are not
sufficient: `/proc/uptime` changes bytes while reporting stable regular-file
metadata. Restricting the cache to known local filesystems would not fix the
second counterexample. On the orb's ext-family filesystem, a writer kept a
shared writable mapping open, let the file settle for 250 ms, and then wrote
through the same dirty page. The open descriptor read `other` before the
second write and `third` after it, with identical device, inode, mode, size,
mtime and ctime. Even a fresh stat on each lookup cannot distinguish them.

The [rejected prototype and raw correctness controls](rebaseline-495c68bc/rejected-file-memo.tar.gz)
record the failing test and a reproducible mapped-write check. No performance
claim or product change is based on this trial.

### Narrow package-list reuse control

The existing root `go list -deps` result for the pinned `hey` fixture has
214 records. Following `Imports` from `requester` finds 209 of them. Their
map by import path matches a standalone requester probe after normalizing
`DepOnly`, but the ordered streams differ. In particular the root probe
visits `encoding` first and the standalone requester probe visits
`internal/goarch` first. The root probe cannot replace the standalone
stream as-is. This control emits no extra handoff, but it does not resolve
Go's context-sensitive PGO and diagnostics or separately owned deferred
target promises. See the [two native streams and comparison](rebaseline-495c68bc/narrow-projection.tar.gz).

### Rejected trial: request fewer fields from deferred Go probes

The [native fixture matrix](rebaseline-495c68bc/check_narrow_reuse.py) and
[raw results](rebaseline-495c68bc/narrow-reuse-matrix.tar.gz) compare standalone
and caller dependency records across build tags, GOFLAGS, GOOS/GOARCH, cgo,
tests, automatic PGO, and a missing dependency. A missing dependency reports
different import stacks, and the caller test probe does not include the
library's standalone test variants. The plain projection is also incomplete
for implicit cgo imports. The independent probe results are not interchangeable.

A trial dropped only `Standard`, `ForTest`, and `IgnoredOtherFiles` from
`go_package_probe` JSON. The legacy resolver still requests all three. The
deferred lowerer does not consume them. The reduced native field list left
the order, retained fields, and stderr unchanged in the tested fixture
matrix. The Struo trace assertion failed on the baseline and passed on the
trial; all three build probes still ran in their original order. The paired
harness checked executable behavior, the settled graph, and the discovery
diagnostic after an edit. The trial changes probe cache keys and had no
useful warm-build gain on this fixture. No change is proposed.

| Scenario | Before, median / exploratory p95 | Trial | Native Go |
| --- | ---: | ---: | ---: |
| Warm no-op build | 9.2 / 9.6 ms | 9.4 / 9.7 ms | 33.2 / 34.3 ms |
| Warm edit build | 389.5 / 418.6 ms | 389.3 / 414.3 ms | 204.2 / 218.1 ms |
| Settled discovery | 142.8 / 143.7 ms | 142.4 / 145.3 ms | 19.4 / 21.3 ms |
| Discovery after edit | 109.7 / 110.5 ms | 110.0 / 113.8 ms | 20.4 / 22.0 ms |

Both Struo binaries used the same local release build settings from the
phase attribution run. There were 20 rotated samples per scenario and mode,
plus untimed traces. The [paired evidence](rebaseline-495c68bc/field-projection-paired.tar.gz)
contains the patch, exact binary hashes, raw samples, checks, and harness.
The native matrix does not establish equivalence for every Go SDK, readonly
module-cache round, or multi-main automatic PGO configuration.

### Warm-edit action timeline on `495c68bc`

Twelve paired diagnostic rounds used the clean local release build with
debug logging enabled, the same pinned fixture, and native Go as control.
End-to-end medians were 416.8 ms for Struo and 214.8 ms for native Go. The
extra traced round is excluded. These results locate costs, not production
tail latency.

| Struo warm-edit phase | Median |
| --- | ---: |
| Session start to seed command preparation | 106.7 ms |
| Receipt validation marker to seed command preparation (within the above) | 100.6 ms |
| Three Go package-list commands combined | 57.5 ms |
| Seed exit to root probe preparation | 5.3 ms |
| Root exit to requester probe preparation | 2.9 ms |
| Requester exit to build preparation | 3.9 ms |
| Final `go build` command | 213.0 ms |
| Final command exit to session finish | 18.2 ms |
| Binary capture (within the above) | 12.0 ms |

The preparation timestamps are existing log boundaries, not isolated
measurements of Starlark execution. Medians need not add up. The largest
remaining gap is before the first package probe; the gaps between probes
and binary capture are smaller. The [raw profile](rebaseline-495c68bc/warm-action-profile.tar.gz)
contains every warm-edit Struo session log, the paired timings, the untimed
exec traces, harness, and checksums.

### Warm-edit work before the first probe

Another 12 paired diagnostic rounds on `495c68bc` added timing spans in a
detached release build. Struo's warm-edit median was 392.9 ms, versus
209.7 ms for native Go. Each phase below ran exactly once per timed Struo
edit, and all 12 derived-graph cache lookups missed.

| Phase | Median |
| --- | ---: |
| Execution prelude initialization | 16.10 ms |
| Derived-graph cache decision | 0.11 ms |
| Graph derivation | 80.75 ms |
| Resolver source assembly (within derivation) | 0.05 ms |
| Resolver parse (within derivation) | 3.29 ms |
| Resolver module evaluation (within derivation) | 6.98 ms |
| Resolver callback (within derivation, includes host observations) | 61.86 ms |
| Graph-tool discovery | 0.007 ms |

The two prelude sources had the same length (292,617 bytes) and SHA-256 in
all 12 samples. That identifies repeated source, not interchangeable
evaluation: resolver callbacks share a fresh mutable module, while the
execution prelude is frozen. Neither AST reuse nor frozen-module reuse was
implemented or timed. The [raw profile](rebaseline-495c68bc/preprobe-profile.tar.gz)
contains the detached instrumentation patch, all measured phases and counts,
session logs, exact source fingerprints, harness, traces, and checksums.

### Resolver host reads by operation

Twelve more rotated diagnostic pairs on `495c68bc` measured Struo at
390.2 ms per warm edit versus 203.7 ms for native Go. The resolver callback
itself took 62.48 ms on a warm edit, 62.49 ms in settled discovery, and
62.08 ms in discovery immediately after an edit.

| Operation inside resolver callback | Calls / bytes per warm edit | Median warm edit |
| --- | ---: | ---: |
| Full SHA-256 of the Go driver | 4 / 68,656,888 | 29.46 ms |
| SDK `src` tree | 1 / no content hash | 21.49 ms |
| SDK `test` tree | 1 / no content hash | 5.47 ms |
| Other SDK trees | 6 / no content hash | Under 0.25 ms combined |
| Read vendor text | 67 / 1,774,445 | 1.24 ms |
| Read other workspace text | 9 / 34,742 | 0.07 ms |
| Read or hash `go.env` | 7 / 3,535 | 0.02 ms |
| Workspace globs | 2 / not a byte read | 0.88 ms |

Each of the four configuration commands hit its cached result (748 total
serialized bytes per invocation), but its key still required a full driver
hash. The timed driver, `src`, and `test` costs differed by less than 0.2 ms
between either discovery case and warm edits. The SDK `src` and `test`
trees contain 13,401 and 3,841 entries, respectively; no full tree content
hash ran in the measured samples. Settled discovery performed separate
replay validation, including another 21.22 ms for `src` and 5.38 ms for
`test`. Edited discovery did not reach that step.

All 12 warm-edit graph-cache misses occurred before reading or comparing
the stored derivation: the change-tracker snapshot did not supply the
complete source-and-output change window required by the lookup. That
observation does not identify why the tracker lacked the window, or show
that a complete window would make a source edit eligible for reuse.

The [resolver-read evidence](rebaseline-495c68bc/resolver-host-reads.tar.gz)
contains the timing patch, per-path counts and bytes, cache branch markers,
logs, traces, harness, and checksums. No validation was bypassed.

### Rejected hypothesis: derive download policy without the native probe

The [policy differential](rebaseline-495c68bc/download-policy-differential.tar.gz)
compares a policy-only calculator with the actual Go 1.27.3 executable under
the current synthetic policy environment, Struo's normalized environment
without synthesis, and the ambient test environment. It models the Starlark
branch, not the Rust command cache or filesystem replay. The 33 cases record
all seven JSON fields, stderr and raw exit status; seven additional native
controls cover offline, vendor and module download behavior. This is a
correctness experiment, not a measurement of time saved.

Of 29 cases on the modeled snapshot branch, 22 matched on all three outputs.
Invalid `GOEXPERIMENT` (process and user file) and relative `GOPATH` failed
when all seven policy fields were explicit. An SDK-shaped wrapper changed
`GOPROXY` or exited 42; stable and retargeted symlinks showed why the driver
path shape cannot certify its behavior. Relative `GOENV`, a newline in a
process policy value, nonempty `GODEBUG`, and a mismatched installation
remained on the native fallback. The normalized probe intentionally pins
`GOTOOLCHAIN=local` and sets a blank `GOFLAGS`; ambient invalid toolchain
selection failed even when the normalized probe did not.

The stock proxy and checksum endpoints come from the installation's `go.env`,
not compiled defaults in the seven-field response. With those defaults removed
and no user or process settings, all seven fields were empty. The Go binary
does implement the empty `GONOPROXY` and `GONOSUMDB` fallback to `GOPRIVATE`.
An empty `GOVCS` reports empty, even though Go applies built-in VCS rules
when fetching; the checksum service's built-in key mapping is also fetch-time
behavior. Malformed proxy, checksum and VCS values were returned by `go env`
but failed the appropriate downstream downloads. Offline vendor listing
still worked. Keep the native probe: no equivalent skip predicate was found.

### Why the benchmark's warm edits lose the change window

The [tracker-window capture](rebaseline-495c68bc/tracker-window.tar.gz) uses
the same published Linux binary and pinned fixture with no instrumentation
changes. It records the build's actual timestamped barrier request and
response on the same socket, persisted receipt and digest positions, and
separately labeled follow-up requests. All seven warm requests used the
same instance, and their `since` matched both persisted positions.

| Warm control | Initial source window | Initial output window |
| --- | --- | --- |
| Three no-ops | Empty | Empty |
| Nested source edit | `requester/requester.go` | Empty |
| Root source edit, same length | Absent | Empty |
| Root source edit, changed length | Absent | Empty |
| Root source edit, same length and restored mtime | `hey.go` | Empty |

The ordinary root edits changed the root fingerprint, which includes each
immediate entry's size and mtime. The barrier refreshes the source watches
when that fingerprint changes and writes an unknown source journal record.
The preceding saved source generation is then outside the valid window.
In this capture the daemon did not restart; the output journal remained
available. The later position requests registered the same output path and
subsequent replies accounted for output events. The trace did not inspect
kernel watch registrations or expose a distinct journal eviction counter.
The mtime restoration is only a diagnostic control, not a workaround or a
proof that any edit with a complete window qualifies for graph reuse.

A Linux [inotify control](rebaseline-495c68bc/inotify-silent-write.tar.gz)
rules out replacing the current size and mtime check with watch identity
alone. A single-link file changed through a live writable mapping and kept
the same device, inode and size. Its mtime advanced, but neither the file
watch nor its parent-directory watch reported the write. An ordinary write
on the same file produced events on both. Keeping the existing metadata
guard is necessary even with a root topology watch and a correctly fenced
backend epoch. The archive includes the unlanded actual-daemon positive
test patch, not a candidate implementation or a graph-reuse result.
