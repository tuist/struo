# Corrected Forge backend comparison

Narrowing graph-resolution inputs works, but it does not make this Helix workload faster on edits. With corrected inputs, LLVM and Forge take 23.128 and 23.219 seconds cold; first app edits take 3.973 and 4.184 seconds. Cached deferred-graph replay remains substantial with either backend. These are unpublished diagnostic results, not a speed announcement or proof of parity.

## Question and scope

This experiment corrects the broad graph-resolution inputs identified in the [preceding investigation](../2026-12-15-942e3c4b-forge-overhead/RESULTS.md). It compares LLVM and Forge under the corrected configuration and reruns the original configuration as a control on the same host. It changes no production code or compiler binary.

The artifact is Helix's `hx` executable. The sequence covers a cold build, warm no-op, two successive semantic executable edits, one semantic edit in the shared `helix-loader` library, and a revert of both edited files. It does not compare Cargo, the standalone Forge CLI, shared-cache restores, release runtime performance or full-debug builds.

## Pinned inputs and reproduction

- Helix: https://github.com/helix-editor/helix at `1a3fdfda6dfdda4567af6093a6249bb2bb422fc6`.
- Forge: https://github.com/0xtlt/forge v0.2.0, release revision `3d67651fed3d7c99d6664f549d66b2c7a3504063`. The Linux x86-64 archive matched its published SHA-256 checksum. [Release metadata](forge-release-manifest.json) and [checksums](forge-release-SHA256SUMS.txt) are retained.
- Struo: the same unpublished release executable as the preceding investigation, based on `942e3c4b9debc93a74117384b9f4830422484987` plus the retained local integration. SHA-256: `2856d071b0690f814d7e3ad2d1f91f333878f9a0cc4f18d7e52a6070392f5acc`. Build origin: `mise exec -- cargo build --release --bin struo`; the [build log](../2026-12-15-942e3c4b-forge-incremental/build-patched.log) is retained with the earlier run.
- rustc 1.100.1, LLVM 23.1.5. The Forge plugin SHA-256 is `48a6dac65f18d77f1f8fc48ebb79bf9cc2a757e6ae16a179a77d98233bcfde3a`. The harness asserts both executable and plugin hashes before timing.
- Linux x86-64 orb, 16 visible virtual CPUs and about 15.6 GiB visible memory. Cgroup CPU and memory ceilings are unavailable. [metadata.json](metadata.json) and [host.txt](host.txt) retain host details and exact toolchain identity.
- Eight CPU slots, 4 GiB action-reservation budget, 2 GiB incremental-state storage cap. Managed incremental state remains enabled in every route. Forge receives `FORGE_LTO=0` and `FORGE_CODEGEN_THREADS=1`; host tools remain on LLVM.
- Locked dependencies are prefetched, dev debug information is zero, grammar downloads are disabled, and native `tokio_unstable` and `target-feature=-crt-static` flags are retained. Live tracking uses stable log-state paths. The Forge CLI and remote cache are not used.

The only configuration difference is the added `resolver_inputs` list in [struo.toml](struo.toml): Cargo manifests, lockfile, Cargo configuration and Rust toolchain files. Compilation `srcs` retain the original sources, build scripts and templates. Broad controls omit that one line. Cold seeds clear workspace outputs/state and the isolated Struo CAS, including its analysis memo. Toolchains, fetched dependencies, host digest/schema caches and OS page caches remain warm.

[measure.py](measure.py) runs three rotated variant orders, serially, on one working path. Every variant starts with its own cold seed; subsequent scenarios retain that variant's state. There were no concurrent builds or profilers. Exact source patches and artifact checks sit outside each timer. This is a small within-round comparison, not randomized trials or a statistical equivalence test.

To reproduce, prepare the pinned checkout at the harness's disposable path, apply [setup.patch](setup.patch), copy [struo.toml](struo.toml), fetch locked dependencies, and install the matching Forge plugin under the retained `FORGE_HOME` layout. Use the pinned Struo executable, or reproduce it with the retained source patch and new codegen module. Copy the harness to a new results directory and run it through `mise exec -- python3` from the Struo repository. It refuses an existing `raw` directory. Run [analyze.py](analyze.py) afterward to regenerate phase summaries and ratios; extract the raw archive first if loose logs have been removed.

## Results

Seconds, median [minimum–maximum], **n=3 per cell**. All 72 timed builds succeeded and passed exact version and help checks. No observations were dropped or adjusted. No build p95 is estimated.

| Scenario | LLVM broad control | LLVM corrected | Forge broad control | Forge corrected |
| --- | ---: | ---: | ---: | ---: |
| Cold outputs and action cache | 24.908 [22.706–25.924] | 23.128 [21.829–24.575] | 23.467 [22.695–32.330] | 23.219 [22.651–23.760] |
| Warm no-op | 0.010 [0.009–0.011] | 0.009 [0.009–0.010] | 0.009 [0.009–0.012] | 0.009 [0.009–0.010] |
| First app edit | 3.908 [3.582–3.966] | 3.973 [3.899–4.496] | 3.707 [3.655–4.057] | 4.184 [4.106–4.234] |
| Second app edit | 3.828 [3.555–3.945] | 4.063 [4.052–6.489] | 3.731 [3.713–4.080] | 4.333 [4.208–4.334] |
| Shared-library edit | 4.745 [4.693–5.297] | 5.204 [5.121–8.500] | 4.840 [4.812–5.193] | 5.321 [5.219–5.368] |
| Revert executable and library | 5.365 [5.361–6.018] | 5.248 [5.246–6.273] | 5.446 [5.422–5.973] | 5.331 [5.308–5.351] |

Corrected Forge/LLVM ratios of medians are 1.004 cold, 1.053 for the first app edit, 1.066 for the second and 1.023 for the library edit. Medians of within-round ratios are 1.004, 1.053, 1.039 and 1.019 respectively. [paired-ratios.json](paired-ratios.json) retains both estimators and every pair.

The correction itself does not show an edit speedup. Relative to its broad control, corrected LLVM's first/second edit medians are 1.6%/6.1% higher; corrected Forge's are 12.9%/16.1% higher. These losses remain in the report rather than selecting the faster route. The initial resolution is reused, but additional validation and deferred replay still occur, so correcting the declared inputs is not equivalent to optimizing the complete warm path.

Host variation limits small comparisons. LLVM corrected round one's second app edit and library edit report 14.4% and 15.8% aggregate virtual-CPU steal time. Other outliers also exist, including a 32.330-second Forge broad cold build. Steal counters are retained for every sample; they do not explain every slow result or justify normalizing it away. Differences from earlier days are not controlled Struo speedup measurements.

## Narrow inputs remove one invalidation, not deferred replay

Every corrected app/library/revert sample reports zero `workspace manifests moved` invalidations. First app edits reuse the initial derived graph. The correction therefore takes effect, and source files remain ordinary compilation inputs. However, each corrected edit still replays 150 cached deferred expansions, versus 149 for broad app/library edits. These counts are graph-cache records, not compiler invocations.

| Corrected first app edit, median seconds, n=3 | LLVM | Forge |
| --- | ---: | ---: |
| Whole build | 3.973 | 4.184 |
| Final compiler command | 0.559 | 0.533 |
| Outside that command | 3.414 | 3.654 |

The compiler command includes its wrapper and pipe handling; these are enclosing-build measurements, not direct compiler replays. Forge's compiler command is slightly shorter here, while surrounding work more than offsets that difference. Cold command counts remain 333 for LLVM and 388 for Forge, reflecting the integration's separate LLVM host variants.

An untimed clean-cache LLVM seed/edit probe confirms that the corrected loading record contains no executable source-content entry. It still rejects the partially settled graph and falls back to individual expansions. [replay-probe/observations.json](replay-probe/observations.json), the before/after snapshots and logs retain that case. The exact internal reason for the partial-graph rejection is not isolated by this experiment; removing validation would not be a justified fix.

The first untimed probe reused the final broad run's workspace before switching configurations. Its snapshots still included old broad loading evidence. Those observations remain separately under `replay-probe-warm/` and are not evidence about a clean corrected seed. The clean probe clears both workspace state and the isolated CAS before rebuilding. Neither probe enters the timed population.

## Correctness controls passed with both backends

The [correctness fixture](correctness-fixture.tar.gz) has a shared dependency used by the executable, build script and procedural macro. [correctness.py](correctness.py) applies the same narrow input policy and checks observable executable output through dependency edits and reverts, build-script edits, compiler cfg changes, removed and added modules, an added automatically discovered executable target, removal of that target, and a clean rebuild. All 20 controls passed, including two expected target-not-found failures.

The initial correctness harness incorrectly expected the words `not found` in the removed-target error; Struo correctly returned `no target matches`. The harness was corrected to check the structured error, then all controls were rerun in fresh fixture directories. The initial script, partial results, logs and error remain under `correctness-initial*`; this was a harness assertion failure, not stale target discovery. Both real Helix smoke builds passed before the timed population.

Every timed artifact was checked after its timer: two distinct executable prefixes, the changed shared-library version suffix, the original version after revert, and help output. No upstream Helix test suite, full-debug, release-runtime, macOS, Windows, cross-compilation or remote-cache comparison ran.

## Interpretation and next step

The corrected configuration is safe under the controls run here, but it does not remove Struo's remaining graph-replay overhead or establish a Forge whole-build win. Keep LLVM as the default and Forge experimental. The next optimization target is partial/deferred graph reuse on source edits, with correctness checks intact, rather than another claim based on backend code-generation speed.

Only benchmark configuration, harnesses, evidence and the benchmark index changed in this follow-up. The existing local integration remains unchanged. Nothing was committed, pushed, released or announced.

## Evidence

- [metadata.json](metadata.json), [host.txt](host.txt), [struo-source.patch](struo-source.patch), [rust_codegen.star](rust_codegen.star), [rust_codegen.rs](rust_codegen.rs): identity, exact local source and host.
- [measure.py](measure.py), [struo.toml](struo.toml), [setup.patch](setup.patch), [prefetch.log](prefetch.log): workload, preparation, isolation and commands.
- [timings.json](timings.json), [summary.json](summary.json), [phases.json](phases.json), [phase-summary.json](phase-summary.json), [paired-ratios.json](paired-ratios.json): every observation, range, phase count and comparison.
- [analyze.py](analyze.py): regenerates attribution and ratios from the retained samples and raw logs.
- [correctness.json](correctness.json), [correctness.py](correctness.py), `correctness/`, `correctness-initial*`, `smoke/`: successful validation and the retained initial harness failure.
- [replay_probe.py](replay_probe.py), `replay-probe/`, `replay-probe-warm/`: untimed seed/edit diagnostics. Clear workspace state and isolated CAS before invoking the clean probe.
- `raw.tar.gz`, `raw-sha256.json`: original per-build source patches, stdout/stderr, session logs and artifact validation. Archive members were verified against every original file hash before removing loose logs.
