# Nx adapter orchestration

This diagnostic compares two Struo binaries and native Nx on the same generated 41-project workspace. It exercises two `nx:run-commands` tasks, an app consuming a library build output, with six declared tasks per project. This is a synthetic direct-command workload, not a plugin-executor, test-suite, or native Nx performance claim across workspaces.

The fixture uses Node 26.10.0, npm 11.19.1, and the Nx version pinned in the npm lockfile. Each variant gets an independent checkout, dependencies, local cache and runtime data. Installs and seeds are outside the reported timings. Each round replaces the library's input with the same new value in each checkout, times the builds in rotating order, then times no-ops in reverse order. The harness checks the bytes of both outputs and the expected cache status after each invocation. Both watchers are disabled by default. Run a separate experiment with `--watched` to enable the Struo change tracker and Nx daemon. In that mode a no-op can hit Struo's validated build receipt or leave Nx's existing outputs in place instead of restoring them. `samples.json` identifies those paths. Nearest-rank p95 is exploratory; raw samples include all losses and outliers.

```sh
mise exec -- python3 benchmarks/nx-orchestration/run.py \
  --baseline /absolute/path/to/struo-before \
  --candidate /absolute/path/to/struo-after \
  --native --pairs 20 --trace --output /tmp/struo-nx-results
```

Use an idle host. `--trace` retains processes from an extra semantic edit, not a timing sample. `samples.json` retains each timed invocation; `raw/` holds command output, Struo sessions and optional process traces. `meta.json` records binary SHA-256 values, versions and environment controls.

## First round, 2026-11-29

20 matched rounds on a 16-CPU Linux orb, using Rust 1.99.0 release builds. The baseline is Struo `1ebb59e1a8509fe82a8d579e8994cb0722eec5d3`; the candidate has only the workspace output-list hoist in product code. Builds use local caches. Restore work is not timed separately.

| Mode | No-op median / exploratory p95 | Semantic edit median / exploratory p95 |
| --- | ---: | ---: |
| Struo baseline | 0.631 / 0.665 s | 0.679 / 0.707 s |
| Struo candidate | 0.628 / 0.659 s | 0.672 / 0.696 s |
| Native Nx | 0.313 / 0.331 s | 0.329 / 0.348 s |

All 120 timed builds, three seeds, and three traced edits checked both output files and both task cache outcomes. The candidate lost 7 of 20 no-op pairs and 9 of 20 edit pairs to the baseline. The small median improvements do not show practical parity: native Nx was faster in every measured pair in both scenarios. This wall-clock benchmark does not isolate the resolver or measure peak resources.

The [raw samples](results/samples.json), [summary](results/summary.json), [binary provenance and settings](results/meta.json), and [raw archive](results/raw.tar.gz) retain the complete run. The archive contains 216 files and was verified against the original files with `tar --compare`. SHA-256: `e6b2f2ba0649133467092754a4e3d160f5ba2dee7c352d72f0382ba3b2344e9f`.

## Second round: affected-input list reuse, rejected

The candidate computed the final affected-test inputs once per project rather than once per emitted task. It preserved the original order, inputs of filtered tasks and skipped upstream projects, and the distinction between root-project explicit inputs and ordinary root files. Baseline: `04f309f4836a599325cc924bf2b306d97687a413`; same release profile, fixture, modes and 20 paired rounds as above. Compare within this run, not across rounds; all three arms were slower than in the first run.

| Mode | No-op median / exploratory p95 | Semantic edit median / exploratory p95 |
| --- | ---: | ---: |
| Struo baseline | 0.779 / 1.232 s | 0.859 / 1.349 s |
| Struo candidate | 0.782 / 1.195 s | 0.894 / 1.383 s |
| Native Nx | 0.372 / 0.617 s | 0.417 / 0.665 s |

All output and task cache checks passed. The candidate lost 13 no-op pairs and 12 edit pairs against baseline; native Nx won every pair. The reduced bookkeeping did not show an end-to-end benefit, so the resolver change was not shipped. The [patch](affected-inputs/candidate.patch.gz), [samples](affected-inputs/samples.json), [summary](affected-inputs/summary.json), [provenance](affected-inputs/meta.json) and [raw archive](affected-inputs/raw.tar.gz) retain the negative result. The 216-file archive was checked with `tar --compare`; SHA-256: `d666af9b69a32f14bad36ba1c9cbbebc24c1a39dabbbc29fcf47775f70afab55`.

### Watched-mode smoke check

A separate control reused the before binary and native workspaces, set `STRUO_CHANGE_TRACKER=1` and `NX_DAEMON=true`, and alternated six semantic-edit/no-op rounds starting with value `100`. Both outputs were checked every time. Excluding the first, watcher-startup round, medians were 0.134/0.206 s for Struo no-op/edit and 0.269/0.365 s for Nx. Native logs report keeping both outputs on watched no-ops. The first round and all outliers remain in the [samples](affected-inputs/watched-smoke/samples.json) and [command logs](affected-inputs/watched-smoke/raw.tar.gz). This small check reuses prior state, does not isolate the rejected patch, and does not establish parity or p95. Benchmark daemonless and watched modes separately.

## Published shared runtime, 2026-11-29

Baseline: `8db301785682efc11a4be4225fedcca667336259`, which contains the published shared runtime `f769a87e`. Built from unmodified product sources with `mise exec -- cargo build --release --locked -j 6 -p struo-cli`, Rust 1.99.0, on Linux 6.1.155+, 16 AMD EPYC CPUs, 7.78 GiB visible RAM. Struo used its default 5.18 GiB action budget; the native command used `--parallel=1`. These are fresh benchmark workspaces, not a comparison against the earlier Struo binaries.

| Mode | Tool | No-op median / exploratory p95 | Semantic edit median / exploratory p95 |
| --- | --- | ---: | ---: |
| Daemonless | Struo | 0.692 / 0.826 s | 0.750 / 0.931 s |
| Daemonless | Nx | 0.391 / 0.458 s | 0.398 / 0.463 s |
| Own watcher | Struo | 0.095 / 0.099 s | 0.138 / 0.144 s |
| Own watcher | Nx | 0.244 / 0.268 s | 0.296 / 0.371 s |

20 pairs per mode and phase. The median paired Struo/Nx ratios were 1.84 and 1.90 without watchers, and 0.39 and 0.47 with each tool's own watcher, respectively. Native Nx won all daemonless pairs; Struo won all own-watcher pairs. Every measured invocation checked both build outputs and cache outcomes. In all 40 timed watched invocations per tool, logs show Struo reusing the derived graph or the native Nx daemon handling the task execution report. Struo hit both task caches, not the build-receipt shortcut, on watched no-ops. Nx kept both existing outputs on every watched no-op.

Reproduce with the command above, omitting `--candidate`, adding `--watched` in its own run, and using `--trace` only for the daemonless run. In watched mode, Struo uses its tracker with `NX_DAEMON=false`; native Nx uses its daemon. The [daemonless evidence](shared-runtime/daemonless/) and [own-watcher evidence](shared-runtime/own-watched/) include command logs, Struo sessions, complete samples and binary digests. A [superseded hybrid run](shared-runtime/hybrid/) passed `NX_DAEMON=true` to both tools, letting Struo use Nx's daemon for discovery too. It is not included in the table. A [failed daemonless rerun seed](shared-runtime/failed-seed/) is retained separately; Nx's native module failed to load when `/tmp` had only 12 MiB free, so no timings were recorded for that attempt.

These results do not establish daemonless parity. For example, one timed daemonless Struo edit spent 0.531 s from configuration to the start of target analysis, including native graph discovery; that interval alone exceeded native Nx's median wall time. The watcher can avoid re-deriving the graph when it has a validated change window. That does not justify skipping native discovery without a watcher or changing Nx plugin isolation.

## Direct graph transport, rejected

This daemonless diagnostic kept Nx's graph API and plugin isolation but returned the graph via bounded command stdout instead of writing and rereading a workspace file. The candidate was `e84417df1e048c61c70fbbe1fa73551ab85c71fe` with the [recorded patch](graph-stdout/candidate.patch.gz), built with the same release command as above. The before arm reused `8db301785682efc11a4be4225fedcca667336259`, so this run does not isolate the patch from intervening prelude changes.

| Tool | No-op median / exploratory p95 | Semantic edit median / exploratory p95 |
| --- | ---: | ---: |
| Struo before | 0.632 / 0.696 s | 0.674 / 0.807 s |
| Struo candidate | 0.642 / 0.693 s | 0.690 / 1.066 s |
| Nx | 0.333 / 0.378 s | 0.344 / 0.512 s |

All 20 pairs per phase checked both output files and task cache outcomes. The candidate lost 12 pairs per phase to the before binary and every pair to Nx. Review found that taking the final stdout line breaks on plugin exit logging, and that combining the graph and stdout into one 16 MiB allowance rejects some inputs that fit their previous separate limits. The exit-log case reproduced: the candidate failed to decode the graph and the before binary found the target. The [repro patch](graph-stdout/cleanup-repro.patch.gz) includes the candidate's no-file assertion, which is expected to fail on the before binary. The adapter and test changes were dropped. [Samples](graph-stdout/samples.json), [summary](graph-stdout/summary.json), [metadata](graph-stdout/meta.json) and the [verified raw archive](graph-stdout/raw.tar.gz) retain the run and both repro logs.

## After immutable prelude reuse

Rebuilt `5452b869e25d2c044d6decf466908031d3797c8e` with `mise exec -- cargo build --release --locked -j 6 -p struo-cli`. It contains `3c4f19f5b0def812ce7385141ed6cd619e3b1561`. Same pinned Nx fixture and 20 paired rounds per phase. The daemonless run also included the earlier `8db30178` binary, so the comparison does not isolate the immutable-prelude commit.

| Mode | Tool | No-op median / exploratory p95 | Semantic edit median / exploratory p95 |
| --- | --- | ---: | ---: |
| Daemonless | Earlier Struo | 0.649 / 0.714 s | 0.693 / 0.754 s |
| Daemonless | Current Struo | 0.643 / 0.683 s | 0.697 / 0.754 s |
| Daemonless | Nx | 0.345 / 0.390 s | 0.361 / 0.379 s |
| Own watcher | Current Struo | 0.096 / 0.101 s | 0.145 / 0.155 s |
| Own watcher | Nx | 0.234 / 0.277 s | 0.290 / 0.311 s |

Current Struo lost all daemonless pairs and won all own-watcher pairs. Median paired Struo/Nx ratios were 1.83 and 1.97 daemonless, and 0.40 and 0.50 watched, for no-op and edit respectively. Both output files and both task cache outcomes were checked; every timed watched sample had watcher evidence. [Daemonless](immutable-prelude/daemonless/) and [own-watcher](immutable-prelude/watched/) retain the raw samples, logs, and binary digests.

## Combined dependency resolver baseline

Rebuilt `667fb3c5a03e3dbc88f11ef3194fa9ccc215561d` with the same locked release command. The daemonless comparison also includes the previous `5452b869` binary. This comparison measures the combined revision, not the impact of any individual commit.

| Mode | Tool | No-op median / exploratory p95 | Semantic edit median / exploratory p95 |
| --- | --- | ---: | ---: |
| Daemonless | Earlier Struo | 0.638 / 0.764 s | 0.690 / 1.062 s |
| Daemonless | Current Struo | 0.841 / 1.159 s | 0.891 / 0.974 s |
| Daemonless | Nx | 0.342 / 0.425 s | 0.355 / 0.475 s |
| Own watcher | Current Struo | 0.174 / 0.183 s | 0.217 / 0.227 s |
| Own watcher | Nx | 0.224 / 0.246 s | 0.278 / 0.334 s |

Current Struo lost all 20 daemonless pairs per phase and won all 20 own-watcher pairs per phase. Median paired Struo/Nx ratios were 2.48 and 2.57 daemonless, and 0.79 and 0.78 watched, for no-op and edit respectively. The daemonless Struo session logs show that the median interval from invocation configuration to target analysis grew from 0.466 s to 0.611 s (including seeds and traced edits, which are excluded from the wall-time table). This interval includes host graph discovery and other work; it does not attribute the increase to Nx or the combined resolver alone. Both output files and both task cache outcomes passed for every measured invocation, and watcher use was confirmed in all timed watched rows. Raw [daemonless](combined-resolver/daemonless/) and [own-watcher](combined-resolver/watched/) runs retain logs, samples, and binary digests.

## Install-state input filtering, rejected

The Starlark candidate skipped path splitting outside install trees and checked only components following `node_modules` inside them. The candidate was built from `3f34329df374151ebbdffdf74d2e2a888f7ccef4` with the [recorded patch](install-state/candidate.patch.gz), using the locked release command above. The before binary was `667fb3c5`, so this comparison does not isolate the patch from intervening shared changes.

| Tool | No-op median / exploratory p95 | Semantic edit median / exploratory p95 |
| --- | ---: | ---: |
| Struo before | 0.751 / 0.788 s | 0.792 / 0.829 s |
| Struo candidate | 0.753 / 0.784 s | 0.784 / 0.823 s |
| Nx | 0.307 / 0.346 s | 0.321 / 0.346 s |

20 daemonless pairs per phase, all checking both outputs and both task cache outcomes. The candidate lost 10 no-op and 8 edit pairs to the before binary and all pairs to Nx. Median paired ratios versus the before binary were 1.000 and 0.997, respectively. Adversarial review found no predicate mismatch and identified missing test cases for nested paths and build state outside installs. The expanded checks and the rest of the Nx suite passed (24 Shellspec examples). The patch was not shipped because it did not show a clear end-to-end gain. [Samples](install-state/samples.json), [summary](install-state/summary.json), [binary metadata](install-state/meta.json), and the [verified raw archive](install-state/raw.tar.gz) retain the full run.

## Release startup profile

Rebuilt `e54b6bfe959a1167157bc88d9ef8ddcc71843e7d` with the locked release command above. Each row has 20 paired rounds per phase; both outputs and task cache outcomes were checked, and the harness confirmed watcher use on all timed watched runs.

| Mode | Tool | No-op median / exploratory p95 | Semantic edit median / exploratory p95 |
| --- | --- | ---: | ---: |
| Daemonless | Struo | 0.794 / 0.827 s | 0.842 / 0.902 s |
| Daemonless | Nx | 0.323 / 0.361 s | 0.341 / 0.372 s |
| Own watcher | Struo | 0.134 / 0.139 s | 0.178 / 0.189 s |
| Own watcher | Nx | 0.220 / 0.250 s | 0.277 / 0.337 s |

Five separate daemonless cache-hit traces used `strace --seccomp-bpf -f -ttt -e trace=execve,exit_group -s 160`. The median interval from Struo's exec to Nx graph-process exec was 0.261 s; the subprocess itself took 0.291 s median. These traced intervals are diagnostic, not wall-time results. Untraced Struo session logs put the median invocation-configuration-to-target-analysis interval at 0.607 s across 42 invocations including the seed and traced edit. There was one Nx graph subprocess per traced run. No new adapter candidate was selected: the next investigation needs to isolate the startup and native discovery setup before this subprocess, not bypass Nx's graph validation. See the [daemonless samples and traces](startup-profile/daemonless/) and [watched samples](startup-profile/watched/).

## Selective resolver loading

Rebuilt `1acf1903a3bf8775c3a5dcf4903a24586e94e6af` with `mise exec -- cargo build --release --locked -j 6 -p struo-cli`. This revision includes the embedded Starlark export index and selective built-in resolver loading. The comparison with the previous Struo release is across separate runs and does not isolate either change.

| Mode | Tool | No-op median / exploratory p95 | Semantic edit median / exploratory p95 |
| --- | --- | ---: | ---: |
| Daemonless | Struo | 0.570 / 0.606 s | 0.631 / 0.680 s |
| Daemonless | Nx | 0.321 / 0.352 s | 0.334 / 0.365 s |
| Own watcher | Struo | 0.127 / 0.131 s | 0.170 / 0.177 s |
| Own watcher | Nx | 0.229 / 0.248 s | 0.275 / 0.343 s |

20 pairs per phase and mode. Struo lost every daemonless pair (median paired Struo/Nx ratios 1.77 and 1.89 for no-op and edit) and won every own-watcher pair (0.55 and 0.62). The harness verified both task cache outcomes and both output files, with watcher use confirmed for all timed watched builds. The raw [daemonless](selective-resolver/daemonless/) and [own-watcher](selective-resolver/watched/) archives were compared against the originals.

Five separate cache-hit traces using the same command as above put time before the Nx graph process at 0.082 s median, down from 0.261 s. The process still took 0.294 s median, versus 0.291 s previously. Untraced Struo session logs put the median configuration-to-analysis interval at 0.398 s across 42 invocations including the seed and extra traced edit. The startup gap narrowed, but daemonless parity is not reached. Skipping Nx's graph computation would change validation, not just startup cost.

## Linux host-command wait baseline

Rebuilt `a6e7b95c4b7763d7478ba894cc18363fedf574b8` with `mise exec -- cargo build --release --locked -j 1 -p struo-cli`. This revision includes the faster Linux host-command wait and other changes since the previous Struo release; the comparison across runs does not isolate that change. The same fixture ran 20 daemonless pairs per phase.

| Tool | No-op median / exploratory p95 | Semantic edit median / exploratory p95 |
| --- | ---: | ---: |
| Struo | 0.506 / 0.559 s | 0.558 / 0.582 s |
| Nx | 0.303 / 0.345 s | 0.322 / 0.344 s |

Struo lost all 20 pairs in each phase. Median paired Struo/Nx ratios were 1.66 for no-op and 1.72 for edit. Both task cache outcomes and both output files were checked on every measured invocation. Five separate cache-hit traces put the median interval before Nx's subprocess at 0.079 s and the subprocess itself at 0.268 s. The untraced configuration-to-analysis interval was 0.368 s median across 42 invocations including the seed and extra traced edit. See the [samples, summary, binary metadata, and verified raw archive](linux-host-wait/daemonless/).

## Node module compile-cache diagnostic

Rebuilt `27fc5acc62075e624a6c910accce0e7c4a95fc709` with `mise exec -- cargo build --release --locked -j 1 -p struo-cli`. The unchanged daemonless harness verified both task outputs and cache outcomes in 20 pairs per phase. Struo lost every pair: no-op median / exploratory p95 was 0.464 / 0.484 s versus Nx's 0.280 / 0.302 s; semantic edit was 0.512 / 0.522 s versus 0.296 / 0.316 s.

In a separate subprocess-only diagnostic, the same Nx graph program ran with `NODE_COMPILE_CACHE` pointing to an ignored scratch directory or with `NODE_DISABLE_COMPILE_CACHE=1`. Both used the same warmed fixture and native Nx cache, with both daemons off. An untimed seed preceded 20 alternating pairs; each invocation recomputed the graph normally. The decoded graph and named inputs matched in all 42 invocations. Median / exploratory p95 was 219 / 251 ms with Node's compile cache and 252 / 264 ms without it. The enabled variant lost three pairs and produced 367 cache files. This measures only module startup and graph computation, not end-to-end builds or invalidation. Changing the adapter would require a cache outside Nx's observed workspace, a bounded lifetime and size, and verification that task execution and caller-supplied Node settings remain unchanged. No adapter change was made. The [samples, binary metadata, and raw archive](node-compile-cache/daemonless/) include the subprocess measurements and all paired builds.

### End-to-end environment trial

Built `00c5acba1499ea25c05d239463a8700c8c93f96e` with `mise exec -- cargo build --release --locked -j 1 -p struo-cli`. Passed the same binary to both Struo arms with `--candidate-node-compile-cache --native --pairs 20 --trace`. Only the candidate's Struo invocations and their inherited host processes received `NODE_COMPILE_CACHE`, pointing outside all three checkouts. The native reference did not receive it. This is a build-scoped environment trial, not a graph-only cache implementation.

| Tool | No-op median / exploratory p95 | Semantic edit median / exploratory p95 |
| --- | ---: | ---: |
| Struo, unchanged | 0.494 / 0.527 s | 0.546 / 0.579 s |
| Struo, compile cache | 0.454 / 0.495 s | 0.501 / 0.539 s |
| Native Nx | 0.295 / 0.312 s | 0.306 / 0.327 s |

The compile-cache arm won 20 of 20 pairs against unchanged Struo per phase, with median paired savings of 35 ms no-op and 37 ms edit. It lost all pairs to native Nx. The harness verified both task cache outcomes and both output files. The untimed candidate seed left 367 nonempty cache entries totaling 794,012 bytes. The untimed edit and no-op traces each show successful opens of seeded entries; those traces are not timing samples. See the [complete end-to-end run](node-compile-cache/end-to-end/). The result does not establish cold-start economics or safe cache limits for other workspaces.

## Reference behavior

- Nx 22.6.5's [`run-one`](https://github.com/nrwl/nx/blob/22.6.5/packages/nx/src/command-line/run/run-one.ts) requests the project graph. [`createProjectGraphAsync`](https://github.com/nrwl/nx/blob/22.6.5/packages/nx/src/project-graph/project-graph.ts) selects the daemon or computes through the installed plugins and validates workspace files. Reusing its graph snapshot without these checks is not equivalent. Both observed daemonless modes started Nx plugin workers.
- Nx's [`task-hasher`](https://github.com/nrwl/nx/blob/22.6.5/packages/nx/src/hasher/task-hasher.ts) distinguishes task order from dependency output inputs. The app explicitly declares `dependentTasksOutputFiles`. A smoke run with `dependsOn` alone showed the app was incorrectly a benchmark cache hit after the library changed, while the library itself rebuilt. The harness rejects stale output in either variant.
- Nx's [`task-orchestrator`](https://github.com/nrwl/nx/blob/22.6.5/packages/nx/src/tasks-runner/task-orchestrator.ts) looks up successful results by task hash and restores declared outputs; the daemon can attest that existing outputs are already current. [Bazel rules_js `js_run_binary`](https://github.com/aspect-build/rules_js/blob/f5f3e319f89b29ebd7bf542d607efe77316cc515/js/private/js_run_binary.bzl) instead composes explicit source inputs, tool/runfiles, working directory and file/tree outputs into a build action. It does not discover an arbitrary Nx project or infer plugin inputs. The Nx adapter continues to treat discovery and scheduled execution separately.
