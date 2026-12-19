# Helix: Rattle's build ideas applied to Struo's Rust builds

Unpublished diagnostic. At Struo's default `build_script_jobs = 4`, ranking ready work by each target's measured cost made cold `hx` builds 7.5% faster than today's ranking, with a median 3.1% under Cargo in four pairs. With `build_script_jobs = 8`, the same ranking still left Struo 7% slower than Cargo. Ranking by Cargo-style dependent count or by source size did not help. Shared-library edits lose to Cargo by 7.5 to 9.4%, and no idea taken from Rattle addresses that.

## Question and scope

[Rattle](https://github.com/anthropics/rattle) (Apache-2.0, published 2026-12-17 as a single "Initial release" commit, read on 2026-12-19) is a Rust-like verified language whose compiler aims for debug builds ten times faster than Rust's. Its build rules compile each crate against its dependencies' interfaces only, stop an edit at the first crate whose interface is unchanged, keep generic code shared in dev builds, and give the largest work to the first free thread. This run asks which of those ideas apply to Struo's Cargo support and measures the scheduling one. It is the only one Struo lacks that rustc does not block. No code was copied from Rattle.

## Pinned inputs and reproduction

- Helix `1a3fdfda6dfdda4567af6093a6249bb2bb422fc6`, prepared by [setup.sh](setup.sh): the adapter's `setup()` appends, committed locally as `55c6ff4f`, which is the hash `hx --version` prints. `hx` is built in the dev profile with `debug = 0`.
- Host details in [host.txt](host.txt), captured on the same orb after the runs: Ubuntu 24.04, 16 AMD EPYC CPUs, 16 GiB RAM, no visible cgroup limits, ext4 root disk, rustc and Cargo 1.100.1. Both tools were pinned to CPUs 0 to 7. Cargo ran with `-j 8`; Struo with `--cpu-limit 8 --memory-limit 6GiB`, a local cache only, and `[local_execution_state]` enabled (2 GiB).
- Struo `269f7eb74efb6cd2f1f5f0fe6647838fa88d6923`, built with `mise exec -- cargo build --release --bin struo`. [binaries-SHA256SUMS.txt](binaries-SHA256SUMS.txt) lists three binaries:
  - `struo-base` is the unpatched revision.
  - `struo-rank` adds [experiment-rank.patch](experiment-rank.patch), which ranks by transitive dependent count when `STRUO_EXPERIMENT_RANKING=dependents` is set.
  - `struo-exp` adds [experiment.patch](experiment.patch), which also ranks by the longest cost-weighted chain when `STRUO_EXPERIMENT_COSTS=<json>` names a cost file.

  Rebuilding each patch at this revision reproduced both recorded hashes byte for byte.
- Manifests: [struo.toml](struo.toml) sets `build_script_jobs = 8`, as earlier Helix runs did. [struo-default.toml](struo-default.toml) leaves the default of 4, and [struo-jobs1.toml](struo-jobs1.toml) sets 1.
- [oracle-costs.json](oracle-costs.json) gives each target's process time, summed within a build, as the median over the four `base` builds of `cold-rank` ([costs.py](costs.py)). It was not derived from the runs it is evaluated on.
- [size-costs.json](size-costs.json) gives `300 * ln(1 + KB/50)` of each crate's Rust source ([size_costs.py](size_costs.py)). Its flaws are under Results.

The retained scripts are the executed ones, so they keep the paths they ran with:
- the prepared checkout at `/home/user/hx/prepared`;
- route state under `/home/user/hx/state` and `/home/user/hx/cold`;
- the manifests and cost files under `/tmp/hxbench`.

Recreate those paths, or edit the constants at the top of each script, and pass binaries as absolute paths. Session logs carry UTC timestamps; the timing files do not.

| Run | UTC window | Command |
| --- | --- | --- |
| run-base | 15:25–15:27 | `bench-run-base.py run-base 8 base=struo-base` |
| cold-rank | 15:39–15:43 | `cold.py cold-rank 4 rank=struo-rank:STRUO_EXPERIMENT_RANKING=dependents base=struo-base` |
| cold-oracle | 15:48–15:52 | `cold.py cold-oracle 4 oracle=struo-exp:STRUO_EXPERIMENT_COSTS=oracle-costs.json base=struo-base` |
| cold-jobs | 15:53–15:59 | `cold.py cold-jobs 4 base4=struo-base:STRUO_TOML=struo-default.toml base1=struo-base:STRUO_TOML=struo-jobs1.toml oracle1=struo-exp:STRUO_TOML=struo-jobs1.toml,STRUO_EXPERIMENT_COSTS=oracle-costs.json` |
| cold-size | 16:00–16:06 | `cold.py cold-size 4 base4=struo-base:STRUO_TOML=struo-default.toml size4=struo-exp:STRUO_TOML=struo-default.toml,STRUO_EXPERIMENT_COSTS=size-costs.json oracle4=struo-exp:STRUO_TOML=struo-default.toml,STRUO_EXPERIMENT_COSTS=oracle-costs.json` |

The runs used different versions of the scripts:
- `run-base` ran [bench-run-base.py](bench-run-base.py). [bench.py](bench.py) is the same script plus steal recording, which was never used for a retained run.
- `cold.py` grew during the session. `cold-rank` and `cold-oracle` ran before it accepted `STRUO_TOML`, so they used `struo.toml`. Writing per-build `outputs.json` hashes started with `cold-size`. The retained version is the last one, and it reproduces every run with the commands above.

The edit benchmark seeds each tool with an untimed cold build, then runs eight rounds. Each round makes an interface edit (a new `pub const` in `helix-core/src/lib.rs`) and then a body edit (a `black_box` call in `toggle_line_comments` in `helix-core/src/comment.rs`), and rotates the tool order between rounds. Each edit rewrites its file from the original, so the other file keeps its last edit. This is a warm edit sequence in which each tool keeps its own state; the edits are not independent cold starts. Both edits land in `helix-core`, which most of the workspace depends on. No leaf edit was measured.

The cold benchmark empties outputs, caches and Struo state before each build and rotates route order each round. With three or four routes and four rounds, each route goes first once or twice. The OS page cache is not dropped.

## Results

Edits, n = 8 pairs, median seconds [range]:

| Edit | Cargo | Struo | Paired Struo/Cargo |
| --- | ---: | ---: | ---: |
| Interface | 2.609 [2.566–2.790] | 2.816 [2.765–2.927] | 1.075 |
| Body | 2.625 [2.589–2.721] | 2.870 [2.816–2.940] | 1.094 |

Cold builds, n = 4 per route, median seconds. Ratios are medians of paired ratios.

| Experiment | Build-script jobs | Baseline | Candidate | Cargo | Candidate/baseline | Candidate/Cargo | Baseline/Cargo |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Dependent count | 8 | 22.128 | 21.940 | 19.221 | 0.991 | 1.141 | 1.154 |
| Oracle costs | 8 | 22.959 | 21.284 | 19.805 | 0.930 | 1.072 | 1.159 |
| Default ranking | 1 | 20.665 | 20.551 | 19.748 | 0.993 | 1.044 | 1.050 |
| Oracle costs | 1 | 20.665 | 19.186 | 19.748 | 0.926 | 0.981 | 1.050 |
| Source-size costs | 4 | 21.562 | 21.463 | 20.741 | 0.996 | 1.041 | 1.048 |
| Oracle costs | 4 | 21.562 | 20.021 | 20.741 | 0.925 | 0.969 | 1.048 |

The baseline in rows 3 and 4 uses 4 jobs.

Two of the 12 oracle builds gained nothing over their pair:
- `cold-oracle` round 3 took 23.445 s, a ratio of 1.018. `helix-lsp-types` started at 3.9 s, but `helix-core` did not start until 10.0 s.
- `cold-jobs` round 4 gave a ratio of 0.997.

At 1 and 4 jobs, the oracle and Cargo ranges overlap. Four pairs per cell show a direction; they do not support a p95, parity, or equivalence claim. Steal was at most 0.4% in cold samples and was not recorded for the edit run.

`size-costs.json` is flawed, so the source-size row does not show that source size can't predict cost:
- Workspace host twins fall back to a default cost of 100. For example, `cargo_helix_loader-host` gets 100 and `cargo_helix_loader` gets 257.
- Workspace build-script targets get their whole crate's size.

## Correctness

Every timed build exited 0, and its `hx --version` printed `helix 25.07.1 (55c6ff4f)`.

The 12 Struo builds in `cold-size` cover three rankings. In those builds, 9,717 of 9,732 output files are byte-identical under every ranking, including `hx` (`b95d652d…`). The other 15 are workspace `.rlib` files compiled with incremental state. They differ on every build, including between two baseline builds; their `.rmeta` files do not. [determinism.json](determinism.json) summarizes this. It was made by [determinism.py](determinism.py) from per-build hash files, which are not retained (about 1 MB each).

Twenty workspace action digests also differ between two baseline builds ([digests.py](digests.py)). We did not establish why. Ranking does not change either effect.

We did not run Helix's tests or compare Struo's `hx` with Cargo's byte for byte; their output paths differ.

## Interpretation and limitations

Struo already compiles from interfaces, as Rattle does. An rlib's dependents start when rustc reports its `.rmeta`.

Early cutoff also exists, as far as rustc allows. When an edit leaves a crate's `.rmeta` byte-identical, its dependents' action keys do not change. This run measured no such edit. Any change to the tokens of exported items changes the crate hash, and every dependent's output embeds that hash. Body edits therefore cannot stop early without a compiler change.

Shared generics are already rustc's default at opt-level 0. A quick backend is the Forge and Cranelift work that earlier runs covered.

Scheduling is where Struo lost cold builds. Its unweighted depth ranking fills the slots with deep, cheap chains such as `gix-*`:

| Build-script jobs | Ranking | `helix-lsp-types` starts at |
| ---: | --- | ---: |
| 8 | today's | 9.5–10.2 s |
| 8 | oracle | 5.1–5.3 s (3.9 s in round 3) |
| 4 | today's | 7.95–8.22 s |
| 4 | oracle | 4.05–4.22 s |

Counting dependents moves `helix-core` from about 9.7 s to 7.6 s, but leaves `helix-lsp-types` where it was (9.62–9.67 s, against 9.50–9.71 s for the baseline). Few crates depend on `helix-lsp-types`, yet it takes about 4 s.

The build-script reservation may matter as much as ranking:
- The baseline/Cargo ratio is 1.15 to 1.16 at 8 jobs and 1.05 at 4. Those come from different sessions, never from one paired run.
- In `cold-oracle` round 1, the `tree-house-bindings` host script waited 3.1 s after compiling, until eight slots were free, and `helix-term` waited on it.
- At 4 jobs, the same wait is 0.10 to 0.21 s under today's ranking and 0.47 to 0.91 s under the oracle.
- The edit run also used 8 jobs.

The edit gap is consistent with Struo's own per-action work along the chain, not scheduling. In `run-base` body round 3:
- the first rustc started 0.17 s after the session began;
- each dependent started 5 to 7 ms after its dependency's `.rmeta`;
- `hx` started 29 ms after the 117 MB `helix-term` rlib finished;
- the session ended 50 ms after `hx` finished.

Cargo's equivalent overheads were not measured, so we cannot assign the whole 0.21 to 0.25 s gap to these steps.

The oracle reuses costs from earlier builds of the same graph. It stands for a build with history, not a first build. A deeper chain such as Codex's could gain more or less; measuring it needs a host with 80 GB free on one disk.

The experiment patch is not production code:
- It silently falls back to today's ranking when the cost file is missing or not valid JSON. Start times in the logs confirm that every candidate route changed the order.
- It counts unknown targets as 1 ms.
- It recomputes ranks on every deferred expansion.
- It weights in milliseconds, so a chain longer than about 17 minutes would outrank deferred expansions.

## Evidence

The timing files are [run-base](run-base-timings.json), [cold-rank](cold-rank-timings.json), [cold-oracle](cold-oracle-timings.json), [cold-jobs](cold-jobs-timings.json) and [cold-size](cold-size-timings.json). Session logs and stderr for every build are in `raw.tar.gz`. Cargo ran with `--quiet` and has no timeline.

To regenerate the summaries, run `python3 summary.py run-base-timings.json` and `python3 coldsum.py cold-size-timings.json base4`. `timeline.py` prints one session log as an action timeline.
