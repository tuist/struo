# Head Start: Helix

[Helix](https://github.com/helix-editor/helix) is a modal terminal text editor
written in Rust. We build its `hx` binary with Cargo and with Struo, which
loads the graph from Helix's Cargo manifests without Struo configuration.
Thanks to the Helix maintainers for making their work available.

The historical shared-cache and early live-checkout measurements below have
a compiler-configuration mismatch: Cargo applies Helix's `tokio_unstable`
and `target-feature=-crt-static` flags, while Struo omits them. Those results
remain diagnostic observations, not an apples-to-apples parity claim. The
Forge comparisons below explicitly retain those native flags.

## Selective Forge frontend threads

The [matched follow-up](runs/2026-12-16-942e3c4b-forge-stack/RESULTS.md)
cut median cold development builds from 31.095 to 28.596 seconds, cold
release builds from 46.081 to 39.715 seconds and release library edits from
21.559 to 16.527 seconds. App edits saved 29 to 47 ms. These are three
pairs per scenario on unpublished Struo builds with the same Forge plugin.

## Graph reuse and Forge workers

The [three-way Helix rerun](runs/2026-12-16-942e3c4b-forge-workers/RESULTS.md)
found that the earlier Forge fixtures listed an absent templates directory.
That prevented Struo from reusing the saved graph. Removing the unmatched
pattern reduced the first development edit from 4.496 to 1.189 seconds on
the same binary. Treat the older edit timings below as replay-heavy controls.

With the corrected fixture, four workspace Forge workers reduced the first
release edit from 2.010 to 1.316 seconds and the release library edit from
27.838 to 20.875 seconds. The development app edit rose to 1.338 seconds.
Cold development medians were 31.941 and 34.223 seconds; cold release medians
were 46.593 and 43.452 seconds. All figures are unpublished medians of three
runs. Cold times varied widely. The report includes ranges, no-ops, reverts,
successive edits, validation and all controls.

## Matched Cargo, Forge and Struo comparison

The [2026-12-16 matched comparison](runs/2026-12-16-942e3c4b-forge-matched-021/RESULTS.md)
adds the published Forge v0.2.1 CLI and Cargo, with the same compiler,
requested profiles, eight CPU slots, and empty build outputs and local
caches before every cold seed. Three rotated rounds cover both development
and release. All 144 timed artifacts pass semantic version and help checks.

| Median seconds, n=3 | Cargo + LLVM | Forge CLI | Unpublished Struo + Forge |
| --- | ---: | ---: | ---: |
| Development cold | 22.025 | 16.301 | 25.860 |
| Development first app edit | 1.455 | 4.748 | 4.424 |
| Development second app edit | 1.475 | 1.566 | 4.694 |
| Development shared-library edit | 2.739 | 6.333 | 5.634 |
| Release cold | 45.848 | 25.676 | 47.006 |
| Release first app edit | 17.121 | 0.683 | 4.781 |
| Release shared-library edit | 24.998 | 11.415 | 28.570 |

Native Forge improves cold and release builds here, with a development
first-edit and shared-library-edit cost. The existing Struo integration
does not retain its cold-build benefit. Forge's CLI uses Forge host tools,
frontend parallelism and its own store; Struo's integration retains LLVM
host tools and limits compiler parallelism. Struo also replays 150 cached
deferred expansions on edits. These are workflow comparisons, not isolated
backend timings or a Struo speedup announcement.

All routes disable whole-program LTO, replacing Helix's normal thin-LTO
setting because this integration does not support it. Development debug
information is disabled. Dependencies, toolchains and OS page caches remain
warm. The report retains ranges, the Struo + LLVM control, exact settings,
store hits, failed smoke setup attempts and correctness evidence. Runtime
performance and shared caches were not measured.

## Corrected Forge backend comparison

The [2026-12-16 corrected comparison](runs/2026-12-16-942e3c4b-forge-corrected/RESULTS.md)
narrows graph-resolution inputs without removing compilation sources. Three
rotated rounds compare both backends and retain the broad-input controls.
All 72 timed artifacts pass exact version and help checks; 20 separate
correctness controls pass across the two backends.

| Corrected configuration, median seconds, n=3 | LLVM | Forge |
| --- | ---: | ---: |
| Cold outputs and action cache | 23.128 | 23.219 |
| First semantic app edit | 3.973 | 4.184 |
| Second semantic app edit | 4.063 | 4.333 |
| Shared-library edit | 5.204 | 5.321 |

Narrowing the inputs removes the initial source-triggered graph invalidation,
but edits still replay 150 cached deferred expansions. The first app edit's
compiler command takes 0.559 seconds with LLVM and 0.533 with Forge; work
outside that command takes 3.414 and 3.654 seconds. The corrected configuration
does not improve app-edit medians against the broad-input controls. The report
retains ranges, host variation, correctness checks and untimed replay probes.
These unpublished diagnostics establish no Forge whole-build speedup and do
not compare Cargo, shared caches or release-runtime performance.

## Experimental Forge overhead diagnostic

The [2026-12-15 backend diagnostic](runs/2026-12-15-942e3c4b-forge-overhead/RESULTS.md)
uses the same unpublished Struo executable with LLVM and Forge, retains the
native compiler flags, and measures three rotated rounds per route. With
managed incremental state, LLVM takes 27.849 seconds cold and 4.244/4.132
seconds for successive semantic app edits; Forge takes 28.596 seconds cold
and 4.451/4.354 seconds for those edits. The earlier large penalty does not
reproduce consistently, but these samples do not establish parity.

About 3.5 seconds of a Forge app edit occurs outside the final compiler
command. Cold Forge builds execute 388 command actions against LLVM's 333,
largely because host tools retain LLVM dependencies. The report keeps all
four routes, ranges, failed profiling attempts and raw evidence. This is
neither a Cargo comparison nor a shared-cache or general speedup claim.

That experiment's explicit configuration also treats Rust sources as
graph-resolution inputs. Every app edit therefore reloads the graph and
replays 149 cached expansions. Forge's host variants enlarge these records.
The corrected comparison above narrows these inputs and repeats correctness
checks and timings; it preserves this earlier experiment separately.

## Shared-cache measurement

Measured on 2026-11-28, median of three runs on a 16-CPU, 8 GiB Linux orb,
with Cargo 1.99.0 and Helix revision `1a3fdfda6dfd`.

**This measures an unpublished release CI artifact**, stamped `struo 2.33.0`,
from [source revision d60d86f9](https://github.com/tuist/struo/commit/d60d86f9b32b8663c81ba9e0dc943dcdc5c5baa7).
The Linux packaging job succeeded in
[Actions run 46075910899](https://github.com/tuist/struo/actions/runs/46075910899),
but the overall release failed. Do not describe this as a published release.
The binary checksum and complete provenance are in [meta.json](results/meta.json).

| Scenario | Cargo | Struo, 2 ms / 5 Gbit/s |
| --- | --- | --- |
| Fresh checkout, unchanged | 18.0 s | 1.7 s |
| Fresh checkout, leaf file edited | 18.9 s | 9.2 s |
| Fresh checkout, core file edited | 18.2 s | 10.9 s |

- A no-change fresh checkout downloads 19.6 MiB of compressed response bodies
  and compiles none of the 232 targets in the root graph. All 21 measured
  fresh restores were complete cache hits.
- Network conditions still matter. A fresh restore takes 5.1 s at
  20 ms / 1 Gbit/s, 9.5 s at 40 ms / 200 Mbit/s, and 30.0 s at
  150 ms / unlimited bandwidth. The last case loses to Cargo.
- Edits require more traffic: the leaf case downloads 106.3 MiB and uploads
  111.6 MiB; the core case downloads 92.2 MiB and uploads 170.3 MiB.
  At 40 ms / 200 Mbit/s, these builds take 26.9 s and 28.4 s, slower than Cargo.
- With no shared cache, Struo takes 17.7 s, close to Cargo's 18.0 s fresh build.
- Cargo's incremental compilation wins in a checkout it already built:
  leaf edits take 1.6 s versus Struo's 7.2 s; core edits take 2.9 s versus 10.2 s.
  Struo rebuilds crate actions without mutable incremental compiler state.

## Latest live-checkout incremental profile

The [20-round indexed-readiness diagnostic](warm-incremental/completed-readiness-indexed/README.md)
retains 446 successful timings across seeded baseline → candidate → baseline
blocks. Candidate leaf comment edits measured 1.956 s median for Struo against
1.642 s for Cargo. Exploratory p95 was 2.146 s against 1.744 s. The compiler
configuration caveat above applies; this does not establish parity.

All 20 candidate leaf traces confirm executable compilation overlaps library
capture, by a median of 158.429 ms. Full source and generated-input validation
remain enabled. Core comment edits measured 1.022 s against 2.471 s, and
consecutive no-ops 0.026 s against 0.089 s, with the same caveat. Every outlier,
source patch, binary checksum and raw log is retained. Sequential block drift
and shared compiler history also limit causal attribution.

The run predates a subsequently reproduced and fixed admission race: a source
edit while waiting for an output lock could cache new output under the old
prepared key. Fresh validation now checks the source components of that key
before execution, as well as all declared inputs before publication.

### Earlier journal profile

The [final 20-round live-checkout profile](warm-incremental/live-profile-journal/README.md)
includes opt-in managed compiler state, persistent host-file digests,
fresh generated-input validation, duplicate-output CAS reuse and the bounded
watcher path journal. It measures unpublished local changes, with Cargo's
incremental compilation enabled and the same comment edits for both tools.

| Scenario | Cargo median / exploratory p95 | Struo median / exploratory p95 |
| --- | ---: | ---: |
| Consecutive no-op | 0.084 / 0.086 s | 0.026 / 0.027 s |
| Accumulating leaf comment edits | 1.904 / 3.053 s | 2.418 / 5.074 s |
| Accumulating core comment edits | 2.479 / 2.865 s | 1.118 / 1.228 s |

Leaf edits remain 27% slower by the ratio of medians. Core comment edits and
consecutive no-op builds favor Struo. Both tools had slower leaf timings than
in the [preceding live profile](warm-incremental/live-profile/README.md);
retain its different timings and the final run's outliers. These sequential
phases do not isolate a regression or prove parity.

A separate [journal control](warm-incremental/journal-control/README.md)
verified graph reuse after about 28,000 native-build events per trial. The
old watcher lost source history in all three trials; the new watcher retained
the actual edit in all three. Median Struo time fell from 1.556 to 1.242 s in
that small control, with the same main executable in both phases.

The final profile keeps one live checkout and separate compiler states,
alternates edit-build order, and retains all 120 measured builds plus two
seeds. It does not rerun the shared-cache network matrix or measure semantic
edits, missing-state reconstruction or other toolchains. No new video uses
these local measurements.

## Earlier snapshot-restored incremental experiment

[Warm incremental results](warm-incremental/RESULTS.md) measure an unpublished
working-tree build with managed local compiler state enabled, on the same
pinned Helix revision and toolchain. Twenty balanced, interleaved rounds per
case retain Cargo's native incremental compilation and Struo's workspace-local
state. This is a local-only experiment, not a new network-profile matrix.

| Scenario | Cargo median / p95 | Struo median / p95 |
| --- | ---: | ---: |
| No change | 0.076 / 0.086 s | 0.770 / 0.889 s |
| First leaf comment edit | 1.602 / 1.746 s | 3.182 / 3.878 s |
| Accumulating leaf comment edits | 1.667 / 1.843 s | 3.145 / 3.378 s |
| First core comment edit | 2.335 / 2.503 s | 2.101 / 2.328 s |
| Accumulating core comment edits | 2.419 / 2.655 s | 2.141 / 2.245 s |

The core cases are competitive in this sample, but the leaf cases remain
roughly twice Cargo's time and no-op overhead remains substantial. This does
not meet the overall native warm-edit goal. Build p95 is exploratory, not an
equivalence test or a request-latency percentile.

Each trial restores an independent snapshot at the same working path and root
inode outside the timer. Snapshot I/O warms page caches, and the change tracker
is disabled. These are not measurements of an untouched interactive checkout.
The edits append comments; semantic-edit performance and output-only shared
restores are not covered. These timings do not isolate Starlark evaluation.

[Validation](warm-incremental/validation.json) checks 202 successful builds,
including two seeds, 100 matching source-patch pairs, binary and evidence
checksums, and all measured Struo session logs. No measured build reset or
evicted managed compiler state. No-op builds have zero rustc cache misses;
each edit case has two. Compiler-action counts do not measure how much work
rustc reuses internally. The raw archive retains logs, timings and patches;
[meta.json](warm-incremental/meta.json) and the retained harness identify the
source, setup, parameters and exact local binary.

## Paired cache optimization experiment

[Cache optimization results](cache-optimization/RESULTS.md) compare two
unpublished local builds: the same baseline revision above, and that revision
with negotiated availability batches, independent metadata admission and
batched output publication. These are Struo-versus-Struo measurements, separate
from the Cargo comparison above. The experiment does not enable rustc's
incremental state.

Fresh restores improve by 9.5–9.9% on the shaped network profiles. At 150 ms
RTT the median drops from 29.690 s to 26.823 s, and requests fall from 1,226
to 1,069. Warm-edit results remain mixed: the leaf case at 150 ms improves
3.2%, but its loopback median regresses 5.6%. Core edits at 150 ms improve
only 0.2%. Three runs do not establish statistical equivalence.

[The native performance bar](cache-optimization/NATIVE.md) adds a subsequent
Cargo phase with the same prepared commit, working path, toolchain, dev
profile and comment edits. Cargo takes 16.670 s fresh, 1.505 s for a warm
leaf edit and 2.247 s for a warm core edit. Patched Struo beats the fresh
Cargo build at 40 ms / 200 Mbit/s, taking 8.459 s, but loses at 150 ms,
taking 26.823 s. Even with a loopback shared cache, its warm edits take
6.767 s and 9.110 s. These results do not meet native warm-edit parity.
The native phase follows the Struo matrix rather than interleaving with it.
Cargo keeps incremental compilation enabled; each edit restores the same
native warm snapshot outside the timer.

The harness restores the same baseline remote seed before each build. Fresh
restores start without local artifacts; edit builds restore identical warm
local and target-cache snapshots. It alternates binary order within pairs,
uses the same edits and paths, and disables the change tracker for both
versions because restoring snapshots invalidates watcher subscriptions.
Both versions retain read-write caching. Snapshot restoration and server
startup fall outside the timer.

[summary.json](cache-optimization/summary.json) records binary hashes, source
provenance, build settings, individual timings, request p95, body bytes and
compiled-target counts. [source.patch](cache-optimization/source.patch)
captures the runtime changes. The raw archive also retains the harness as run
and verification logs. Request p95 is not a build-time p95 estimate.

[Validation](cache-optimization/validation.json) confirms zero compiled
targets for all fresh restores, two for leaf edits and eight for core edits,
with no HTTP 5xx in the 72 measured Struo builds. Body totals match in all edit
pairs; three fresh pairs differ by 45–80 bytes out of 19.6 MiB. Both mixed
client/server version controls restore without compiling root-graph targets.
The [batching-only pilot](cache-optimization/pilot-batching-only/RESULTS.md)
predates the admission fix and does not show a high-latency fresh-restore gain.
Keep it separate from the final comparison.

To repeat a paired experiment, build the baseline and patched executables
with identical toolchains, features and release settings. Use separate Cargo
target directories to prevent one checkout from reusing the other's compiled
packages. Move existing comparison results and ignored comparison state before
rerunning. The comparison harness also runs the native baseline phase:

```sh
BASELINE_REVISION='<full baseline commit>' \
PATCHED_REVISION='<full patched commit, or baseline plus retained source patch>' \
BUILD_NOTES='<toolchain, features and release profile settings>' \
RUNS=3 PROFILES='loopback:0:0 rtt-50ms:50:0 rtt-150ms:150:0 home:40:200' \
mise exec -- benchmarks/head-start/compare.sh helix /absolute/baseline /absolute/patched
```

## Fairness and validation

Both tools use the same project setup and the same edit within each round.
We disable Helix's grammar download and set dev-profile debug information to
zero for both. The harness clears inherited Cargo build/profile overrides.

Each measured Struo build starts with a shared-cache snapshot containing only
the original seed build. Copies and server startup happen outside the timer.
This prevents an edit built under one network profile from warming later
profiles, and prevents edit variants from evicting the baseline lookup.
Fresh checkouts also start with an empty local Struo cache. Built-checkout
measurements retain local build state for both tools.

The run produced 89 timing samples. We checked all 72 measured Struo logs:
no-change builds compiled zero root-graph targets, leaf edits compiled two,
core edits compiled eight, and cold builds compiled all 232. Two additional
build-script helper targets sit outside the reported root graph.
No request returned HTTP 5xx across 104,242 logged requests, including seeds.

The proxy simulates request RTT, an extra RTT on new connections, and shared
bandwidth per direction. Its regression test measured about 610 ms for a new
connection and 302 ms for a reused one at 300 ms configured RTT.
This is application-level shaping, not TCP/TLS emulation: it does not model
packet loss, congestion control or TLS negotiation. Transfer totals count
HTTP bodies, excluding headers. Reported p95 values pool request samples
across three runs; three builds are insufficient for a build-time p95 claim.

Earlier results used a proxy that did not enforce its new-connection delay,
and ran on different dates with different Cargo timings. Do not treat the
old-to-new time difference as a controlled Struo speedup measurement.

## Graph and video

We map 500 first-parent commits onto the pinned revision's 232-target graph.
55% touch no matched target sources; the 90th percentile invalidates eight
targets. This estimates invalidation using the current graph and source globs,
not actual builds at each historical revision. Manifest changes can alter
dependencies and are counted separately.

The video replays Struo target completions from the median measured run.
It uses one Cargo per-unit timeline, scaled to each scenario's median duration,
so Cargo edit scenes illustrate dependency order rather than independently
traced edit builds. Completion records do not expose exact action start times.

## Results and reproduction

- [Results tables](results/RESULTS.md): timings, bandwidth, request p50/p95/p99,
  transfers and graph-history estimates.
- [Summary](results/summary.json): individual build durations and aggregates.
- [Raw measurements](results/raw.tar.gz): timing files and proxy request logs,
  including seed builds. No credentials or internal tracing logs.
- [Bottleneck investigation](INVESTIGATION.md): compiler-state controls,
  high-latency request analysis and publication isolation, with raw evidence.
- [Method](../AGENTS.md): network profiles and project adapter contract.

Use a published release for future marketing runs. To reproduce this particular
unpublished run, download the Linux artifact from the Actions run above, verify
its archive checksum, and retain the provenance parameters:

```sh
STRUO_BINARY=/absolute/path/to/struo \
STRUO_SOURCE_REVISION=d60d86f9b32b8663c81ba9e0dc943dcdc5c5baa7 \
STRUO_BUILD_ORIGIN='Unpublished Linux release CI artifact, GitHub Actions run 46075910899' \
mise exec -- benchmarks/head-start/run.sh helix
```
