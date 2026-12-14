# Building OpenAI's Codex with Struo and Cargo

The workload is the root `codex` CLI binary from [openai/codex](https://github.com/openai/codex) at `6837a0f91427b6e31a8b360befacdab0552bbc36`, built from its existing Cargo manifests. It includes the TUI, app server, and core crates, rather than the smaller `codex-execpolicy` tool.

The [Struo 3.3.0 comparison](runs/2026-12-14-3.3.0/README.md) uses the published Linux release, with its identity and the executed harnesses attested before timing. The record retains every observation, including a failed Struo cold attempt and Cargo runs that exhausted the output filesystem before a successful capacity-safe rerun.

| Root Codex CLI | Struo 3.3.0 | Cargo 1.99.1 |
| --- | ---: | ---: |
| Cold, empty client downloads/build caches, one invocation | Failed at 35.826 s | 568.628 s |
| Warm no-op, median of 3 | 0.044818 s | 0.426200 s |
| Successive CLI leaf edits, median of 3 | 9.411910 s | 6.434249 s |

Struo's no-op ratio of medians is 9.51× faster; its edit median is 46.28% slower. A separate Struo-only second-checkout local-cache check took 19.999 s, with 3,538 hits and 17 misses. Struo's failed cold invocation and successful 224.876 s resume do not establish a cold-build speedup. Both tools used native defaults on the same 16-CPU host and compiler; Cargo kept incremental state. Storage was memory-backed for both, but Cargo's successful rerun put downloads on a separate mount. See the retained run for exact commands, differences and limits.

The [development-build diagnostic](runs/2026-12-14-development/README.md) retains earlier observations, failures, raw logs, and their limitations. It is not a benchmark of a published Struo release. Its numbers must not be substituted for missing cells in the release run.

## Unpublished download and output-capture fixes

The [fixed-build rerun](runs/2026-12-14-4ffbda6f-fixed/README.md) measures source revision `4ffbda6f`, including bounded download retries and budgeted parallel output capture. It completed the cold build in one invocation despite 17 recovered response-body stalls. These are separate unpublished measurements, not replacements for the 3.3.0 record.

| Root Codex CLI | Unpublished Struo `4ffbda6f` | Cargo 1.99.1 |
| --- | ---: | ---: |
| Cold, empty client downloads/build caches, one invocation | 251.300475 s | 498.477982 s |
| Warm no-op, median of 3 | 0.042214 s | 0.421019 s |
| Successive CLI leaf edits, median of 3 | 8.613222 s | 5.571807 s |

Struo's cold ratio is 1.984× faster and its no-op ratio of medians is 9.973× faster. Its edit median remains 54.59% slower than Cargo. Both routes use Rust 1.99.1, line-table debug information, the same bundled LLD 23.1.1, and section garbage collection. Cargo retains incremental compiler state; Struo does not. Cargo's recursive dependency fetching also differs. The run report preserves these differences, raw timings, binary validation, sampled storage usage, verification failures and the remaining edit-path breakdown.

Each retained run keeps its actual harness and reproduction instructions. Copy the harness into a new results directory before running it; never run it in a retained evidence directory. The machines need enough space for dependency checkouts as well as build outputs. On this Codex revision, a 23.2 GB output-and-dependency filesystem was insufficient for Cargo's default incremental development build.

These are exploratory runs, with single cold observations and three successive warm samples per scenario. They do not establish tail latency, full semantic equivalence, remote-cache performance, or performance across Cargo workspaces.
