# Helix dependency-input recovery

Recovering the unpublished dependency-input optimization reduces Struo's warm
leaf-edit median from 4.274 s to 2.338 s (45.3%) and core-edit median from
3.333 s to 1.584 s (52.5%). Leaf edits remain slower than Cargo. This experiment
does not establish cold-build improvement or general native parity.

## Question and scope

Compare the published baseline with a reconstruction of the archived Helix
thread's unpublished input-assembly optimization on one idle Linux orb. This
is a local release-build diagnostic, not a tagged-release marketing comparison.
The recovery includes ordered definition-input groups, FxHashMap accumulation,
completed-outcome reuse, and a cached analysis-key hash prefix. Resource-pool
reservations bound cached groups; eviction preserves active readers. Early
producer inputs never populate groups for completed outputs.

The source capture `cap_01a2387f8bdd727c8e39fb2bcc66e28e` recovered 48 files
from archived thread `T-01a235fe-deb8-7575-a774-805bd36aa784`, based on
`9998e9bf`. The candidate reconstructs only the relevant optimization against
current code. It excludes the later unverified compact-v4 experiment, deferred
batching and resolver/fetch changes. Historical test counts are not evidence
for this candidate.

## Pinned inputs and reproduction

- Baseline source: `283af68e71f650f3ca83380ca096c5739f91a57d`.
- Baseline executable SHA-256:
  `d78e9ed1db299b0f31a22214e515de3ed6015f9f723d551fdbb7a21029935a09`.
- Candidate: the same baseline plus `meta.json`'s source patch and the
  separately retained new `definition_inputs.rs`.
- Candidate executable SHA-256:
  `7af6d732fb85470ee3c2b79f8c31d3895e25107a45be6fa21a3184f06ae73105`.
- Both executables: `mise exec -- cargo build --locked --release -p struo-cli
  --bin struo -j 8`. Build logs are under `checks/`.
- Reconciled publication base: `6167591ebb7a8ee058bef431d1af4ee7b0835f83`.
  Its two subsequent commits change only an RFC and Kotlin benchmark files;
  `git diff 283af68e..6167591e -- Cargo.toml Cargo.lock crates` is empty.
  The measured executable remains pinned to the baseline and patch above.
- Helix: https://github.com/helix-editor/helix at
  `1a3fdfda6dfdda4567af6093a6249bb2bb422fc6`, `helix-term`'s `hx` binary.
- Cargo.lock SHA-256:
  `53f4bb5a5f653dbaf8ed6fb5223e83e51b659e8fc6120bcba861e29a0aadf29b`.
- Rust/Cargo 1.100.1, Linux x86-64 AMD EPYC orb, 16 visible CPUs and about
  16 GiB memory. Both tools use affinity 0-7; Cargo uses eight jobs and Struo
  eight slots with a 6-GiB scheduling budget, not an RSS cap. Host/tool versions
  are in `meta.json`; container memory-ceiling files were unavailable.
- Identical tracked setup in `setup.patch.gz`: dev debug=0 and automatic grammar
  downloads/builds disabled. Preserve Helix's compiler flags and native
  incremental defaults. Struo incremental state is enabled with a 2-GiB limit.
- Fixed inherited environment, with Cargo profile/build/target, rustflags and
  compiler-wrapper overrides removed. Native outputs live outside the shared
  checkout. No concurrent builds, profiling or rendering during measurement.
- Local cache only, warm dependencies, outputs, compiler state and OS page
  cache. No remote cache, page-cache flush or new clean/restore population.

The exact commands and edited paths are in `run.py` and every sample's argv.
Prepare the pinned Helix checkout with the decompressed `setup.patch.gz`, retain independently
built native/Struo states, and place the two pinned binaries at the recorded
paths. The scripts refuse existing evidence destinations. Use new destinations
and fresh comment prefixes for another experiment.

The original driver runs ten baseline pairs before twenty candidate pairs,
then ten baseline pairs after restoring baseline workspace/cache state. The
restore invalidated the live filesystem watch: all 37 final Struo controls
logged a nine-second event-barrier timeout. Their native partners and timings
remain in the original evidence, but this entire 74-build block is excluded
from the corrected comparison. `check-original.py` fails on this block; its
failure log is retained.

The retry stops only this workspace's identified tracker process, leaves
directories in place, primes the baseline, and repeats its final ten-pair
block with new comment/semantic prefixes. Receipt reuse returns without a
product change. `retry.py` preserves its commands and method. The final
baseline starts from the retained live state rather than an independent
snapshot, a departure from the original design. Both controls bracket the
candidate with similar edit times: leaf 4.243/4.281 s and core 3.336/3.331 s.

Replay the retained observations without compiling:

```sh
mise exec -- python3 benchmarks/head-start/helix/runs/2026-12-03-283af68e-recovery/check.py
```

For a new experiment, run `run.py` in a new destination, then restart only the
benchmark workspace's tracker before `retry.py` if the saved-state restore
triggers the documented failure. Do not treat a timeout-inflated control as
evidence of a speedup.

## Results

Seconds, end to end. Each main cell has twenty sequential observations. Native
and Struo order alternates within pairs. Ratios divide Struo's median by Cargo's
median. Build p95 is exploratory nearest-rank, not a production tail estimate.

| Population | Variant | n/tool | Cargo median | Struo median | Struo/Cargo | Cargo / Struo p95 |
| --- | --- | --- | --- | --- | --- | --- |
| Unchanged | Baseline | 20 | 0.073398 | 0.008591 | 0.117 | 0.076912 / 0.009737 |
| Unchanged | Recovered | 20 | 0.073055 | 0.008820 | 0.121 | 0.077598 / 0.009428 |
| Novel leaf comments | Baseline | 20 | 1.436 | 4.274 | 2.976 | 1.469 / 5.303 |
| Novel leaf comments | Recovered | 20 | 1.469 | 2.338 | 1.591 | 1.523 / 2.469 |
| Novel core comments | Baseline | 20 | 2.169 | 3.333 | 1.537 | 2.297 / 3.664 |
| Novel core comments | Recovered | 20 | 2.198 | 1.584 | 0.721 | 2.208 / 1.641 |
| Semantic version change | Baseline | 5 | 1.496 | 3.324 | 2.222 | Not estimated |
| Semantic version change | Recovered | 5 | 1.503 | 1.424 | 0.947 | Not estimated |
| Semantic revert | Baseline | 5 | 1.467 | 2.894 | 1.973 | Not estimated |
| Semantic revert | Recovered | 5 | 1.510 | 0.969 | 0.642 | Not estimated |

Single source-revert controls, excluded from edit medians:

| Block | Leaf Cargo / Struo | Core Cargo / Struo |
| --- | --- | --- |
| Baseline before | 1.413 / 4.612 | 2.152 / 3.301 |
| Recovered | 1.478 / 2.332 | 2.182 / 1.637 |
| Baseline retry after | 1.432 / 4.325 | 2.393 / 3.602 |

Separate primes, excluded from all main populations:

| Block | Cargo | Struo |
| --- | --- | --- |
| Baseline before | 4.002 | 29.429 |
| Recovered | 0.088511 | 24.318 |
| Original invalidated baseline after | 0.074834 | 12.502 |
| Corrected baseline after | 2.201 | 3.029 |

These primes start from existing build state, include identity/state validation
costs, and are not clean acquisition or cache-restoration timings. The original
preparation and acquisition costs remain in the earlier published-main report.
This recovery did not remeasure them.

`accepted-summary.json` retains full ranges and eligible p95 values. Original
`summary.json` includes the invalidated final block and must not be used as
the corrected comparison. `after-retry/summary.json` describes the retry alone.

## Correctness and interpretation

Independent validation checks all 372 successful builds and 186 matching
version/help pairs, including the excluded controls. The accepted 298 builds
include forty unchanged receipt hits without local commands, eighty settled
leaf/core graphs without environment invalidation or tracker errors, and ten
semantic changes plus their reverts. Both tools execute the expected changed
version prefix and then the original prefix. Source files finish restored.

The recovery reduces preparation before the first compiler: leaf bucket
median 2.314 to 0.392 s; core 2.025 to 0.327 s. Compiler-occupancy medians stay
similar (leaf 1.379/1.393 s; core 0.651/0.645 s). `check.json` retains additive
per-observation phases; separate bucket medians must not be summed.

Cargo controls drift by about 2.3% for leaf and 1.4% for core across variants.
The recovered core comment edits beat Cargo here; leaf edits remain 59.1%
slower. The two tools can compile different intermediate sets when comments
leave metadata unchanged. These results do not prove arbitrary core semantic
edit safety, full-editor equivalence, byte-identical artifacts, cold-build
parity or shared/cloud-cache acceleration. No animation accompanies this
recovery-and-publication change.

Fresh candidate verification, with logs under `checks/`:

- CLI analysis unit suite: 289 passed, seven ignored.
- Frontend unit suite: 563 passed.
- Cargo workspace integration: 22 passed.
- Output restoration integration: ten passed.
- Deferred graph integration: 56 passed, one failed. The memory-handoff test
  `scheduled_handoff_rejects_insufficient_usable_memory_without_hanging`
  unexpectedly succeeds on both the recovered candidate and clean baseline
  `283af68e`. Separate reruns reproduce the same failure (12.90/12.33 s).
  The fixture is unchanged; this is a pre-existing local failure.
- Clippy for CLI/frontend, all targets with warnings denied: passed.
- Formatting and diff whitespace checks: passed.
- Release ShellSpec graph action/fingerprint, Rust graph and Cargo-native
  selections: 42 examples, zero failures, two existing skips.

No full workspace or full ShellSpec pass is claimed. Separate prior full-main
CI had Linux/macOS ShellSpec failures; a later documentation-only green run
skipped runtime jobs and does not clear them. This change imports no CI repair.

## Evidence

- `meta.json`, `setup.patch.gz`, `struo.toml`, `definition_inputs.rs`: exact binary,
  source and fixture provenance.
- `run.py`, `retry.py`, `samples.jsonl`, `after-retry/`: executed drivers and
  all observations, including the invalidated population.
- `raw.tar.gz`: stdout/stderr, executed version/help outputs and immediately
  captured compressed session logs for original and retry builds. The checker
  reads this archive without extraction.
- `check.py`, `check.json`, `accepted-summary.json`: independent status,
  output, receipt, graph, phase and summary validation.
- `check-original.py`, `checks/invalidated-original-validation.log.gz`: the
  original failed acceptance check, preserved before the retry correction.
- `checks/`: losslessly compressed fresh product checks and both release-build logs.
