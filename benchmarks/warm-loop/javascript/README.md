# JavaScript test selection and warm-loop controls

Build two Struo binaries with the same toolchain and profile, one immediately
before and one immediately after the selection change. Run on idle Linux with
Node 26.10.0 and npm 11.19.1:

```sh
BASELINE_REVISION=<source-commit> CANDIDATE_REVISION=<source-commit> \
  mise exec -- node benchmarks/warm-loop/javascript/run.mjs \
  /path/to/baseline /path/to/candidate /new/results/directory 20
```

Append `--cli-only` after the pair count for an orchestration-only change.
This checks that both executables generate identical adapters, skips the
adapter microbenchmarks, and still pairs both Struo executables with native.

The lockfile pins Jest 30.5.2, Vitest 4.1.12, and their dependencies. Two Struo
workspaces and a native workspace have independent installations, homes, and
caches. The harness seeds each once outside the summaries. It alternates
adapter pairs and rotates CLI order. Each command gets the same corresponding
source edit; the harness checks the actual native and normalized case IDs or
names and statuses after timing. Raw command timings, exit statuses, stdout,
and stderr are retained, including seeds and slower runs. The p95 is an
exploratory nearest-rank statistic, not a latency guarantee or parity test.

- **Synthetic adapter:** Times Node startup, argument construction, a canned
  report copy, normalization, and output write together. The report holds three
  assertions per selected case, including same-name misses in a second file.
  This intentionally stresses the membership check; it is not a distribution
  claim about native runners. The harness verifies byte-identical normalized
  reports and unchanged native reports. The 4,000-ID case needs Linux's larger
  process-argument budget. It does not override a production limit.
- **Filtered runner:** Times the generated adapter against each pinned native
  runner, not the full Struo command. It selects 22 of 64 distinct test cases
  in the same file, then checks both reports. Neither adapter benchmark
  separately times normalization or measures peak RSS.
- **Whole CLI control:** Runs the full Struo and native test CLI paths with a
  semantic edit, then repeats with unchanged inputs. Struo uses its local cache,
  768 MiB budget, two CPU slots, and no change tracker. Native uses its default
  caches and runs all 64 cases both times. Jest runs in-band, Vitest with one
  worker. The native command produces the same native JSON but does not create a
  Struo inventory or normalized report. The Struo controls do not exercise the
  changed membership check. No remote cache or network shaping is measured.

## Results, 2026-11-29

The before and after executables use the repository's `bootstrap` profile:
Struo crates are unoptimized, while dependencies are optimized. These figures
are not a release-build comparison. Times below are median / exploratory p95
in milliseconds, with 20 samples per cell. A loss is a pair where the candidate
took longer than the baseline. The paired delta is the median of the individual
candidate-minus-baseline differences, not the difference of column medians.

| Scenario | Before | After | Native | Paired delta | Losses |
| --- | ---: | ---: | ---: | ---: | ---: |
| Synthetic adapter, 64 selected | 37 / 44 | 38 / 45 | | 0 | 10/20 |
| Synthetic adapter, 4,000 selected | 142 / 158 | 64 / 74 | | −79 | 0/20 |
| Filtered Jest adapter, 22 selected | 253 / 270 | 256 / 273 | | +1 | 12/20 |
| Filtered Vitest adapter, 22 selected | 290 / 304 | 289 / 303 | | −2 | 6/20 |
| Jest edit | 1,463 / 1,548 | 1,483 / 1,572 | 189 / 199 | −1 | 9/20 |
| Jest unchanged | 1,245 / 1,325 | 1,224 / 1,298 | 185 / 193 | −8 | 9/20 |
| Vitest edit | 1,457 / 1,553 | 1,448 / 1,542 | 241 / 260 | −8 | 9/20 |
| Vitest unchanged | 1,209 / 1,296 | 1,197 / 1,359 | 239 / 269 | +1 | 10/20 |

The large synthetic adapter run improved in every pair, with matching output
bytes. These measurements show no meaningful wall-time gain for the real
filtered commands at this size. Whole-command Struo remained slower than the
native CLI in all four measured scenarios. The native `hit` rows in the raw
files are unchanged-source reruns, not result-cache hits.

All 409 commands completed, including three installs and six seeds. A separate
pass over the raw stdout verified the exact target cache status on all 160
measured Struo CLI runs: 80 misses after edits and 80 hits on the repeat.
[Provenance](results/meta.json), [adapter hashes](results/adapter-sha256.json),
[summary](results/summary.json), [all samples](results/samples.json), and
[raw command output](results/commands.jsonl.gz) retain all observations.

### Release diagnostic

A separate three-pair diagnostic used the bundled two-file examples, the same
Jest, Vitest and Node versions, and an optimized Struo binary. It did not reuse
the 64-case matrix above. Native and Struo passed the same two cases, including
the changed assertion on every edit. Struo had the expected edit misses and
unchanged hits. All 32 calls, including the seed round, are in the
[raw diagnostic](results/release-control-commands.json.gz). The ad hoc timing
script failed when printing its summary after all calls and checks; the medians
below were computed separately from the saved successful calls.

| Scenario | Struo release median, ms | Native median, ms |
| --- | ---: | ---: |
| Jest edit | 1,400 | 314 |
| Jest unchanged | 1,033 | 178 |
| Vitest edit | 895 | 294 |
| Vitest unchanged | 586 | 290 |

Three pairs do not support a meaningful p95. Native parity was not observed.
Release executable SHA-256:
`17f2cd684accaba8111a22a6ea16dc37192d485cfc9830327e83259027c5d588`.
The binary contains the same selection hunk, based on public main at
`99068bf49d6c4085340f8f0ed53f3ef771fad96d`.

The earlier public-main debug process traces for [Jest](results/jest-original-edit.execve.gz)
and [Vitest](results/vitest-original-edit.execve.gz) each record four Node/runner
version-probe pairs on a warm edit. Traces identify subprocesses, not reliable
wall latencies. Removing one duplicate declaration in Starlark would not remove
the probes repeated by separate validation passes.

### Optimized baseline on the 64-case fixture

Use the whole-command harness in release-vs-native mode with a new output
directory. These measurements use a `cargo build --locked --release -p
struo-cli -j 6` binary, with `CARGO_PROFILE_RELEASE_DEBUG=0`, from
`04f309f4836a599325cc924bf2b306d97687a413`, before the shared incremental
orchestration update:

```sh
BASELINE_REVISION=04f309f4836a599325cc924bf2b306d97687a413 \
  mise exec -- node benchmarks/warm-loop/javascript/run.mjs \
  /path/to/release/struo --against-native /new/results/directory 20
```

| Scenario | Struo release median / p95 | Native median / p95 | Pairs slower than native |
| --- | ---: | ---: | ---: |
| Jest edit | 1,402 / 1,499 | 198 / 223 | 20/20 |
| Jest unchanged | 1,136 / 1,196 | 195 / 249 | 20/20 |
| Vitest edit | 1,379 / 1,539 | 265 / 304 | 20/20 |
| Vitest unchanged | 1,089 / 1,202 | 263 / 290 | 20/20 |

Times are in milliseconds; p95 is exploratory. The harness verified exact case
identities, statuses, and 40 edit misses and 40 unchanged hits. Native used
its own warm cache and reran all cases on each invocation. These numbers do
not apply to the later shared baseline. See [provenance](results/release-native-20/meta.json),
[summary](results/release-native-20/summary.json), [samples](results/release-native-20/samples.json),
and [raw output](results/release-native-20/commands.jsonl.gz).

### Published shared release baseline

The same 20-pair command and release build profile were rerun with
`BASELINE_REVISION=3944091b345d977f61d31f628f0a245d58c8977b`:

| Scenario | Struo release median / p95 | Native median / p95 | Pairs slower than native |
| --- | ---: | ---: | ---: |
| Jest edit | 1,214 / 1,232 | 186 / 191 | 20/20 |
| Jest unchanged | 979 / 995 | 185 / 188 | 20/20 |
| Vitest edit | 1,205 / 1,224 | 239 / 243 | 20/20 |
| Vitest unchanged | 947 / 968 | 239 / 242 | 20/20 |

These are separate runs, not randomized pairs between the two Struo revisions.
The remaining whole-command gap persists in release. The harness repeated the
same correctness and cache-status checks. See [provenance](results/shared-release-native-20/meta.json),
[summary](results/shared-release-native-20/summary.json), [samples](results/shared-release-native-20/samples.json),
and [raw output](results/shared-release-native-20/commands.jsonl.gz).

## Failure-report normalization

Run the paired adapter and native controls with the same pinned toolchain:

```sh
mise exec -- node benchmarks/warm-loop/javascript/failure-prefix.mjs \
  <baseline-source-revision> <bounded-prefix-source-revision> 20 > samples.jsonl
```

The harness extracts the embedded adapters from the source revisions and uses
separate installs and homes. Both adapters must produce byte-identical native
and normalized reports for the canned inputs. The real runner controls verify
the failing exit, assertion status, and normalized message prefix. Native
does not normalize the report or perform the adapter's Jest config read. The
table measures adapter or native runner invocations, not the full Struo CLI.

| Scenario | Before median / p95 | After median / p95 | Native median / p95 | Paired median delta | Losses |
| --- | ---: | ---: | ---: | ---: | ---: |
| Synthetic, small | 32.8 / 37.0 | 33.0 / 37.8 | | +0.9 | 14/20 |
| Synthetic, 2.5 MB native report | 57.2 / 64.7 | 40.5 / 44.8 | | −18.0 | 0/20 |
| Jest, large failure | 267.4 / 298.8 | 268.3 / 293.1 | 210.2 / 222.5 | −3.3 | 9/20 |
| Vitest, large failure | 294.2 / 324.7 | 293.0 / 313.0 | 272.7 / 286.1 | −0.8 | 7/20 |

Times are in milliseconds. The p95 is exploratory. The large synthetic report
improved in every pair, but there was no clear real-runner wall-time gain and
neither adapter reached native latency. The change bounds the temporary array
to 4,000 Unicode code points, not the memory for the native report or ANSI
scan. Independent Node 26.10.0 forced-GC probes with 80 failures checked that
the final prefix retained about the same heap as the old implementation;
a rejected substring variant retained 24–48 MB more in those probes. These
are retained-heap checks, not peak RSS measurements.

See all samples, including losses, from the [primary run](results/failure-prefix.jsonl.gz)
and the [earlier run of the same adapter bytes](results/failure-prefix-initial.jsonl.gz).
The [shared-head rerun](results/failure-prefix-shared.jsonl.gz) confirmed the
large synthetic win: 50.9 / 53.4 to 36.4 / 39.2 ms, no losses in 20 pairs.
It also confirmed no clear real-runner gain: Jest 250.3 vs native 199.3 ms,
Vitest 264.0 vs native 242.2 ms. The small synthetic case lost 15/20 pairs.

## Inventory-only normalization

Inventory now collects exact case IDs without allocating normalized execution
records. It still rejects duplicates, malformed reports, failed collection,
and empty reports. To rerun the adapter measurement:

```sh
mise exec -- node benchmarks/warm-loop/javascript/inventory.mjs \
  <baseline-source-revision> <inventory-source-revision> 20 > samples.jsonl
```

The pinned runners load, but do not execute, 4,000 real test declarations
using the same no-match name filter. Direct native runs produce JSON, not a
Struo inventory. The harness verifies the native case names and skipped
statuses, plus exact sorted inventory contents and matching inventory bytes.
The 50,000-case synthetic report isolates the generated adapter invocation
from native collection, not from Node startup or file I/O.

| Scenario | Before median / p95 | After median / p95 | Native median / p95 | Paired median delta | Losses |
| --- | ---: | ---: | ---: | ---: | ---: |
| Synthetic, 50,000 cases | 77.5 / 79.9 | 69.3 / 71.6 | | −7.7 | 0/20 |
| Jest, 4,000 cases | 320.2 / 324.3 | 313.6 / 332.0 | 260.8 / 264.5 | −1.3 | 9/20 |
| Vitest, 4,000 cases | 264.4 / 271.5 | 263.5 / 271.0 | 240.0 / 245.1 | −1.8 | 6/20 |

Times are milliseconds and p95 is exploratory. These measurements show a
synthetic adapter win, not a clear native-runner or whole-command win. The
[raw pairs](results/inventory.jsonl.gz) include all losses and the extracted
adapter checksums. The candidate was recorded from a local snapshot; it has
the same adapter bytes as the inventory change. For the separate whole-CLI
control from release `e84417df1e048c61c70fbbe1fa73551ab85c71fe`, see the
[summary](results/pre-compiled-release/summary.json) and
[raw output](results/pre-compiled-release/commands.jsonl.gz).

### Whole-command release after compiled prelude reuse

The same release build and 20-pair whole-command protocol on
`ee505a61e97affde76fcdae0c4e688e3ae80e40d` measured:

| Scenario | Struo release median / p95 | Native median / p95 | Pairs slower than native |
| --- | ---: | ---: | ---: |
| Jest edit | 988 / 1,076 | 188 / 201 | 20/20 |
| Jest unchanged | 737 / 839 | 189 / 199 | 20/20 |
| Vitest edit | 958 / 1,048 | 243 / 258 | 20/20 |
| Vitest unchanged | 702 / 756 | 243 / 261 | 20/20 |

Times are milliseconds. The pinned release predates the inventory change.
Comparing these medians to the pre-compiled run is directional, not a paired
estimate of the shared change. All 80 Struo cache outcomes and exact native
and normalized cases were checked. See [provenance](results/compiled-release/meta.json),
[summary](results/compiled-release/summary.json), [samples](results/compiled-release/samples.json),
and [raw output](results/compiled-release/commands.jsonl.gz).

### Whole-command release after dependency integration

The same 20-pair protocol on optimized Struo at
`667fb3c5a03e3dbc88f11ef3194fa9ccc215561d` measured:

| Scenario | Struo median / p95 | Native median / p95 | Pairs slower than native |
| --- | ---: | ---: | ---: |
| Jest edit | 1,308 / 1,500 | 189 / 196 | 20/20 |
| Jest unchanged | 1,062 / 1,193 | 187 / 199 | 20/20 |
| Vitest edit | 1,297 / 1,417 | 241 / 262 | 20/20 |
| Vitest unchanged | 1,036 / 1,141 | 242 / 260 | 20/20 |

Times are milliseconds; p95 is exploratory. This fixture seeds `node_modules`
with `npm ci` outside the timer and uses explicit Jest and Vitest targets. It
does not time dependency acquisition. The prior Struo release was measured
in a separate run, so this comparison does not isolate the cost of the
dependency integration. All 80 Struo cache outcomes and exact case IDs were
checked. See [provenance](results/combined-release/meta.json),
[summary](results/combined-release/summary.json), [samples](results/combined-release/samples.json),
and [raw output](results/combined-release/commands.jsonl.gz).

## Upstream contracts

- [Jest schedules tests even with a warm cache](https://github.com/jestjs/jest/blob/202dd8a14777c270607c2416bd5034c3c0abc984/packages/jest-core/src/runJest.ts#L429-L440).
  [HasteMap reads a previous index before crawling](https://github.com/jestjs/jest/blob/202dd8a14777c270607c2416bd5034c3c0abc984/packages/jest-haste-map/src/index.ts#L429-L437)
  unless the runner uses `--no-cache`. It is not a test-result reuse contract.
- [Vitest updates results and writes its cache from completed runs](https://github.com/vitest-dev/vitest/blob/9bd8d464e6328c567c2dbcd8fdd977d57a9425c2/packages/vitest/src/node/core.ts#L959-L974).
  [The cache stores file timing/failure data](https://github.com/vitest-dev/vitest/blob/9bd8d464e6328c567c2dbcd8fdd977d57a9425c2/packages/vitest/src/node/cache/results.ts#L68-L111)
  rather than bypassing the test execution.
- [rules_js gathers declared sources and dependencies into runfiles](https://github.com/aspect-build/rules_js/blob/f5f3e319f89b29ebd7bf542d607efe77316cc515/js/private/js_binary.bzl#L819-L845)
  and [wraps the same implementation as `js_test`](https://github.com/aspect-build/rules_js/blob/f5f3e319f89b29ebd7bf542d607efe77316cc515/js/private/js_binary.bzl#L982-L1005).
  [Buck2's JavaScript library rule exposes transitive outputs from explicit actions](https://github.com/facebook/buck2/blob/0f967e6b3c0086d8fcfc9a7da2589bc4380d2428/prelude/js/js_library.bzl#L252-L300).
  Neither is a reason to infer a smaller set of inputs in a live npm workspace.
