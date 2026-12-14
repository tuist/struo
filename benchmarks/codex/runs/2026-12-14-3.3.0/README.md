# Struo 3.3.0 vs. Cargo on Codex, December 14, 2026

This comparison measures the published Struo 3.3.0 release and Cargo 1.99.1 building the root Codex CLI. Struo's no-op median was 44.8 ms versus Cargo's 426.2 ms. Cargo won successive leaf edits, with a 6.434 s median versus Struo's 9.412 s. Struo's failed cold invocation remains separate from its successful resume; it supports no successful cold-build speedup claim.

## Pinned inputs and reproduction

- Upstream: [openai/codex](https://github.com/openai/codex), clean commit `6837a0f91427b6e31a8b360befacdab0552bbc36`, root package `codex-cli`, binary `codex`.
- Struo: [3.3.0](https://github.com/tuist/struo/releases/tag/3.3.0), tag commit `b21609c3113dc9a8cefa480fc4dfa14b5122294b`.
- Official asset: `struo-3.3.0-x86_64-unknown-linux-gnu.tar.gz`, SHA-256 `5ea8f300007b26755f014fd0a4c2a3ca7ca2c5db80f0849f51b3617ef5fd3101`.
- Executed Struo SHA-256: `2194422a847e24351bf38c58023fd0e61b0721b12797c390571afb7fa6b8834f`.
- Executed [`run.py`](run.py) SHA-256: `573ae5cf3949defff4053d6237e1a97afdc6ae65ac3b4cb3a4dab378213e8a78`.
- Executed capacity-safe Cargo [`run.py`](cargo-split/run.py) SHA-256: `89ad6feb96c7a2ead280cbedeee6592a94d0372227b9f1e40d540677396a6033`.
- Host: Linux 6.1.155+, 16 visible AMD EPYC CPUs, affinity 0–15, 46,313,054,208 bytes host-visible RAM, no swap. The cgroup CPU and memory limit files were unavailable at the paths probed; this is not an attestation of an independent container memory cap.
- Rust and Cargo: 1.99.1, host `x86_64-unknown-linux-gnu`; default development profile, no profile, incremental, job-count or Rust flag overrides. Working directories are inside `codex-rs/`, so Cargo reads its checked-in configuration. Cargo retains its default incremental state.
- Storage: `/tmp` and `/dev/shm` are tmpfs, each with capacity 23,156,527,104 bytes, sharing host RAM. Struo's dependencies, caches and outputs share `/tmp`. After Cargo exhausted that mount, a new initially empty run kept outputs on `/tmp` and put `CARGO_HOME` on `/dev/shm`. This is memory-backed storage for both, not identical placement or a disk-backed benchmark.

The complete host snapshot, tool versions, hashes and policy appear in [`attestation-before.json`](attestation-before.json), captured before timing. Observed compiler and linker arguments are retained in the raw archive. The monitor samples process arguments every 100 ms and can miss short-lived processes; matching selected flags does not establish identical compilation units or every compiler argument.

To reproduce, use Linux x86_64 with Python 3.12+, `gh`, Git, the native dependencies Codex needs, and Rust 1.99.1 installed through rustup in the current user's home. Prepare a clean, pinned reference checkout without outputs. Copy the immutable harness into a new directory; it downloads and verifies the official release before measuring. Give the scratch filesystem substantially more than 23.2 GB free, rather than reproducing the capacity failure unintentionally.

```sh
git clone https://github.com/openai/codex.git /absolute/path/to/codex-reference
git -C /absolute/path/to/codex-reference checkout 6837a0f91427b6e31a8b360befacdab0552bbc36
mkdir /absolute/path/to/new-results
cp benchmarks/codex/runs/2026-12-14-3.3.0/run.py /absolute/path/to/new-results/run.py
python3 /absolute/path/to/new-results/run.py /absolute/path/to/new-scratch /absolute/path/to/codex-reference
```

The scratch directory must not exist. The harness deletes its own disposable tool checkouts and caches after recording each tool. It does not delete the supplied reference. Installed toolchains and reference preparation are outside timing; dependency downloads are inside cold timing. The tools run sequentially, Struo first, with separate initially empty homes and download/build caches. Warm edits retain each tool's own state. OS page caches are not reset, order is not randomized, and continuous host contention is not measured.

The actual capacity-safe Cargo harness is preserved separately in [`cargo-split/`](cargo-split/). To repeat that storage layout, copy its `run.py` into another new results directory and invoke it with a new scratch path and the clean reference, as above. Its fixed download directory `/dev/shm/codex-release-3.3.0-cargo-home` must not exist; preflight checks require more than 21 GB free on `/tmp` and more than 6 GB on `/dev/shm`. It removes its own download directory afterward. Its [pre-run attestation](cargo-split/attestation-before.json) records the same host and compiler, with no competing builds. Hypervisor contention and network conditions were not controlled.

## Results

The original [`samples.jsonl`](samples.jsonl) and successful Cargo [`samples.jsonl`](cargo-split/samples.jsonl) are authoritative. Times include CLI startup. Cold, resume, restoration and second-checkout cells are single observations; warm cells report medians of three successive observations, not independent seeded trials.

| Tool and scenario | Seconds | Exit |
| --- | ---: | ---: |
| Struo cold, empty downloads and caches | 35.826037 | 2 |
| Struo single resume after cold failure | 224.875881 | 0 |
| Struo warm no-op, median of 3 | 0.044818 | 0 |
| Struo successive leaf edits, median of 3 | 9.411910 | 0 |
| Struo restore unedited baseline | 3.527314 | 0 |
| Struo second checkout, shared local cache | 19.999195 | 0 |
| Cargo cold, capacity-safe storage layout | 568.627966 | 0 |
| Cargo warm no-op, median of 3 | 0.426200 | 0 |
| Cargo successive leaf edits, median of 3 | 6.434249 | 0 |
| Cargo cold, insufficient filesystem capacity | 521.962608 | 101 |
| Cargo single resume, still insufficient capacity | 4.554734 | 101 |

The Struo cold attempt failed with `made no progress during download for 30s`. Its cause is unresolved. Adding its elapsed time to the resume does not turn it into a successful single-shot cold build. Cargo filled the tmpfs while linking; `rust-lld` terminated with SIGBUS. Those two Cargo failures are infrastructure observations, not valid build-performance results.

Struo's no-op samples are 0.04636539800048922, 0.042595710999194125 and 0.044817721999606874 seconds. Its successive-edit samples are 9.519576349999625, 9.339738194999882 and 9.411910283999532 seconds. Rounded publication medians are 44.8 ms and 9.412 s. No p95 or statistical-equivalence claim is supported.

Cargo's no-op samples are 0.4262003059993731, 0.44012047099931806 and 0.4261470059991552 seconds. Its successive-edit samples are 7.091471994999665, 6.434248949000903 and 6.138814378000461 seconds. The ratio of no-op medians is 9.510 in Struo's favor; Struo's edit median is 46.28% slower. No Cargo second-checkout or optional prefetched/nonincremental modes were measured in this release comparison.

## Correctness and limits

The exact patches insert three distinct `std::hint::black_box` strings into the CLI entry point. Each edit starts from the original source while retaining previous build state. Each successful output ran `--version` and returned `codex-cli 0.0.0`; each edited output contains its unique marker and has a distinct SHA-256. These checks exercise rebuilding and code generation but do not test an observable functional change or Codex's full behavior.

The baseline, restored-baseline and second-checkout outputs have the same SHA-256, `2b01841c2ab2a33cd007005058a9b7cfae2e7de3bd542831e2d1139af80deeca`, and size 1,505,779,016 bytes. Edited outputs are 1,505,779,128 bytes. [`validations.jsonl`](validations.jsonl) retains the individual results. Matching smoke checks or hashes within Struo does not prove semantic equivalence to Cargo.

Cargo's baseline is 1,514,604,312 bytes, SHA-256 `81895a03ffd2f7faf8936e43c5915fecd0486048806ca04032ff771954ca5153`. Its three edited binaries are 1,514,604,752 bytes, each with a distinct hash and its expected marker. Its [validation records](cargo-split/validations.jsonl) retain the checks. Neither tool's full test suite was run.

Captured live arguments confirm both routes used edition 2024, opt-level 0, line-table debug information and `embed-bitcode=no`, linking through GCC 13.3.0's cc/collect2 to the same Rust-bundled LLD 23.1.1. Both passed `--gc-sections`, neither `--icf=safe`. The installed system LLD 18.1.3 was not used. Cargo's compiler arguments confirm incremental state; Struo's do not include it. Struo additionally remaps paths and chooses its own crate metadata identities. These differences and nonidentical binary sizes prevent a byte-equivalence claim.

The no-op uses Struo's resident filesystem watcher. The second checkout reuses a shared local cache on the same host, with 3,538 action hits and 17 misses, no remote service or network shaping. It is neither an unchanged-checkout check nor a zero-rebuild restore. A widely depended-on edit, full semantic-change execution, compiler-option changes, removed-source controls and remote-cache latency were not measured. These results cannot establish an across-the-board improvement over Cargo.

Struo shallow-fetched the patched rusty_v8 repository with submodule recursion disabled; Cargo fetched its submodules too. Struo did not skip that repository entirely. Its median edit session spent approximately 1.755 s before the root compiler command, 6.122 s in the compiler/linker command, 1.379 s until cacheable action completion and 0.138 s until session completion. These are diagnostic intervals, not isolated compiler comparisons. Struo completed 3,555 actions across failure/resume; Cargo logged 1,120 `Compiling` units. The counts use different accounting units and are not directly comparable.

## Evidence

[`raw.tar.gz`](raw.tar.gz), SHA-256 `b804997c41e2a49d53ecc765fbde043244c33a20345bf3ca1e088048b8be0d51`, contains both executed harnesses, pre-run attestations, setup commands, official release metadata, every sample, validation, edit patch, stdout/stderr, sampled compiler/linker/Git arguments, filesystem observations and Struo session logs. Its checksum manifest verifies 107 files. It retains both failed Cargo invocations and an earlier setup failure caught by the clean-source assertion before any build was timed. Re-downloadable release binaries and archives are omitted; their pre-run checksums remain.

Regenerate the warm medians from the original JSON values:

```sh
python3 - <<'PY'
import json, statistics
from pathlib import Path
root = Path("benchmarks/codex/runs/2026-12-14-3.3.0")
for tool, path in (("struo", root), ("cargo", root / "cargo-split")):
    rows = [json.loads(line) for line in (path / "samples.jsonl").read_text().splitlines()]
    for prefix in ("noop-", "edit-sequence-"):
        values = [row["elapsed_seconds"] for row in rows
                  if row["tool"] == tool and row["scenario"].startswith(prefix)]
        print(tool, prefix, "n=", len(values), "median_seconds=", statistics.median(values),
              "range_seconds=", (min(values), max(values)))
PY
```
