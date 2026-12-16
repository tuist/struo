# Matched Cargo, Forge and Struo comparison

Stock Forge improves cold Helix builds in this experiment: 16.301 seconds versus Cargo's 22.025 in development, and 25.676 versus 45.848 in release. The existing Struo + Forge integration retains little of that benefit. Forge also has a development trade-off: the first executable edit takes 4.748 seconds versus Cargo's 1.455, and the shared-library edit takes 6.333 versus 2.739.

## Question and scope

This compares Cargo + LLVM, the published Forge v0.2.1 CLI, unpublished Struo + LLVM, and unpublished Struo + the same Forge v0.2.1 plugin. It answers whether the native Forge workflow helps on a larger real project, and whether Struo's existing integration captures that improvement. It does not isolate the backend from each build tool's scheduling and cache behavior. The [preceding comparison](../2026-12-16-942e3c4b-forge-corrected/RESULTS.md) measured only Struo with two backends, using Forge v0.2.0; these are separate experiments.

The artifact is Helix's `hx`. Each sequence starts cold, then measures an unchanged build, two successive semantic executable edits, a semantic shared-library edit, and a revert of both files. No remote cache participates.

## Pinned inputs and reproduction

- Helix: https://github.com/helix-editor/helix at `1a3fdfda6dfdda4567af6093a6249bb2bb422fc6`.
- Forge: https://github.com/0xtlt/forge v0.2.1, revision `349bab09df746bb4e036789a39e9a7d60cc1ce93`. The published Linux x86-64 archive matches [its published SHA-256](forge-SHA256SUMS.txt). Native Forge and Struo load the same plugin, SHA-256 `7d5f2d7e35aadc1d06e6db78969ba7bd88e4b29812ef2633f93bef17d98da7f7`.
- Struo: the existing unpublished release executable based on `942e3c4b9debc93a74117384b9f4830422484987` plus the retained local integration. SHA-256 `2856d071b0690f814d7e3ad2d1f91f333878f9a0cc4f18d7e52a6070392f5acc`. Build command: `mise exec -- cargo build --release --bin struo`; [build log](../2026-12-15-942e3c4b-forge-incremental/build-patched.log). This follow-up changes no production code.
- rustc and Cargo 1.100.1, LLVM 23.1.5, pinned by explicit executable paths, PATH and `RUSTUP_TOOLCHAIN`. The smoke audit verifies that all recorded rustc executions use the expected compiler.
- Linux x86-64 orb, AMD EPYC, 16 visible virtual CPUs, about 15.6 GiB visible memory. Eight CPUs selected by process affinity. Cgroup CPU and memory ceilings are unavailable. [Metadata](measure-metadata.json) retains host and environment details.
- Cargo and Forge receive `-j8`; Struo receives eight CPU slots. Forge and Struo have 6 GiB scheduling budgets. Cargo has no equivalent memory-reservation budget. Struo's managed incremental-state storage cap is 2 GiB.
- Common manifest profiles: development `debug=0`; release `opt-level=3`, `lto=false`. Helix normally uses thin LTO, which this Struo integration rejects. Disabling it for every route makes the requested profile consistent, but does not reproduce default Helix or Forge's whole-program-LTO headline. Forge's pinned [architecture documentation](forge-architecture.md) confirms that explicit `lto=false` disables its whole-program mode.
- The [setup patch](setup.patch) retains Helix's native `tokio_unstable` and `target-feature=-crt-static` flags, disables grammar downloads, and applies the common profiles. Locked dependencies are prefetched. The selected output and requested crate features agree.

Each route/profile/round deletes `target/`, `.struo/`, the isolated XDG cache, Forge's store, its host-probe cache and its native C/C++ cache before the cold build. Cold Forge logs confirm **zero store hits in all six measured cold builds**. Toolchains, downloaded dependencies and the OS page cache remain warm. This is a cold build-output/cache comparison, not cold disk or toolchain installation.

Native defaults remain enabled: Cargo keeps its incremental behavior; Forge controls its frontend parallelism, host compilation and store; Struo keeps managed incremental state, LLVM host tools and one Forge codegen worker. Native Forge uses four frontend threads on large crates, versus one in Struo. Its cold development compiler calls omit incremental state, unlike Cargo and Struo. These intentional workflow differences are retained, rather than disabling native improvements to favor the integration.

[compare.py](compare.py) runs three rotated route orders, reversing profile order in the middle round, serially on the same working path. Timers include normal cache publication. Version/help validation, source patches and evidence copying happen outside the timer. There were no other builds or profilers alongside the measured population. Separate cold smoke builds use strace and disable the detached change tracker so tracing terminates; none of those timings enters the results.

To reproduce, prepare the pinned Helix checkout at the disposable path in the harness, apply the setup patch and [struo.toml](struo.toml), prefetch locked dependencies, install the published Forge archive with `forge setup --no-download`, and supply the pinned Struo binary. Copy the retained harness to a new result directory. Run through `mise exec -- python3 compare.py smoke`, then `measure`; existing destinations are refused. Run `analyze.py` and `audit.py` to regenerate derived results. Restore archived logs before regenerating. The harness uses absolute local paths; adjust those deliberately for another machine.

## Results

Seconds, median [minimum–maximum], **n=3 per cell**. All 144 timed builds succeeded and passed exact version and help checks. No sample was dropped or normalized. Three observations support exploratory comparisons, not build p95 or statistical equivalence claims.

### Development

| Scenario | Cargo + LLVM | Forge CLI | Struo + LLVM | Struo + Forge |
| --- | ---: | ---: | ---: | ---: |
| Cold | 22.025 [19.700–23.551] | 16.301 [15.242–22.354] | 25.581 [23.247–28.098] | 25.860 [25.844–28.327] |
| Warm no-op | 0.092 [0.089–0.104] | 0.077 [0.074–0.082] | 0.009 [0.009–0.010] | 0.010 [0.009–0.010] |
| First executable edit | 1.455 [1.454–2.146] | 4.748 [4.600–5.623] | 4.080 [3.719–4.442] | 4.424 [3.851–4.526] |
| Second executable edit | 1.475 [1.433–1.775] | 1.566 [1.321–1.575] | 4.181 [3.788–4.626] | 4.694 [3.898–4.790] |
| Shared-library edit | 2.739 [2.577–3.151] | 6.333 [6.243–7.565] | 5.644 [5.012–6.035] | 5.634 [5.110–5.811] |
| Revert | 3.165 [2.630–3.192] | 2.746 [2.612–2.980] | 5.308 [5.048–7.097] | 5.709 [5.125–6.449] |

### Release, without whole-program LTO

| Scenario | Cargo + LLVM | Forge CLI | Struo + LLVM | Struo + Forge |
| --- | ---: | ---: | ---: | ---: |
| Cold | 45.848 [43.925–49.463] | 25.676 [23.661–26.041] | 47.072 [46.766–62.112] | 47.006 [44.026–49.686] |
| Warm no-op | 0.090 [0.090–0.102] | 0.077 [0.077–0.084] | 0.009 [0.009–0.011] | 0.010 [0.009–0.011] |
| First executable edit | 17.121 [16.714–18.078] | 0.683 [0.649–0.754] | 4.550 [4.484–4.935] | 4.781 [4.100–5.199] |
| Second executable edit | 18.095 [16.722–18.523] | 0.669 [0.642–0.812] | 4.859 [4.650–5.235] | 4.746 [4.199–5.213] |
| Shared-library edit | 24.998 [22.221–25.046] | 11.415 [9.316–11.813] | 26.495 [26.164–33.328] | 28.570 [26.488–30.460] |
| Revert | 24.593 [22.393–28.556] | 0.175 [0.148–0.220] | 4.089 [3.896–4.254] | 4.312 [4.033–4.414] |

Cold Cargo/Forge ratios of medians are 1.35 in development and 1.79 in release. The medians of within-round Forge/Cargo time ratios are 0.774/0.519, versus ratios of medians 0.740/0.560. These are distinct estimators. [paired-ratios.json](paired-ratios.json) retains both, for every scenario and control.

Struo + Forge's cold medians are 1.1% higher than Struo + LLVM in development and 0.1% lower in release. Those differences do not establish parity or improvement. Forge's second development edit is much faster than its first, but its ratio of medians to Cargo is 1.062 while the median paired ratio is 0.922; three observations do not resolve a small difference.

Host variation remains visible, including Struo + LLVM's 62.112-second release cold sample and Forge's 22.354-second development cold sample. Aggregate host steal fractions are retained per sample, reaching about 5% in a development Cargo edit and a very short no-op interval. No timing is corrected using those counters.

## The CLI supplies more than a backend

The [compiler audit](compiler-audit.json) checks target, edition, crate type, features, cfg flags, optimization, debug information, assertions, overflow checks, panic mode, LTO request, codegen units, bitcode, CPU/features and incremental presence for `hx`, `helix_term` and `helix_core`. Requested settings match apart from native Forge's deliberate omission of incremental state on cold development builds. [Full recorded compiler arguments](compiler-invocations.json) also expose frontend-thread and backend selection differences.

Cold traces contain the following rustc executions with a separate `--crate-name` argument, **including compiler probes**. These are not unique package counts:

| Profile | Cargo | Forge CLI | Struo + LLVM | Struo + Forge |
| --- | ---: | ---: | ---: | ---: |
| Development | 296 | 296 | 298 | 349 |
| Release | 342 | 342 | 298 | 349 |

Native Forge routes its actual crate compilations through Forge, including host tools. Struo + Forge has 220 Forge and 129 LLVM executions in either profile, including probes, because it keeps LLVM host tools and their dependencies. Native Cargo/Forge also compile some release dependencies separately for host opt-level 0 and target opt-level 3; Struo + LLVM unifies some of those variants. For example, `regex_automata` has two release compilations in Cargo, Forge and Struo + Forge, versus one in Struo + LLVM. The latter is a contextual build-system control, not identical compiler work.

Native Forge's first release executable edit reports one store hit and one compilation in every round. Its release revert reports store hits with no compilation. Those are warm local-store results, not cold backend throughput. The cold development omission of incremental state is visible in the trace and explicitly implemented in Forge's pinned [wrapper](https://github.com/0xtlt/forge/blob/349bab09df746bb4e036789a39e9a7d60cc1ce93/crates/forge-tool/src/wrapper.rs#L815-L835). It leaves the first edit without the incremental state that Cargo seeded; this is a verified mechanism consistent with the first-edit penalty, not an isolated measurement of its entire cost.

A separate [post-measurement probe](cargo-edit-probe/observations.json) seeds a fresh Cargo release output directory, applies the same first executable edit, and runs Cargo with verbose command logging. Cargo invokes rustc for **both `helix_term` and `hx`**, despite the edit touching only the executable source. Its dirty message says `the precalculated components changed`. Both probe binaries produce the expected output. This confirms that the large release-edit ratio includes library recompilation on the Cargo side and store reuse on the Forge side. The probe does not isolate why Cargo invalidates that library; it does not establish a build-script cause. Its builds are excluded from every benchmark statistic.

Struo's first development executable edit spends a median 0.649 seconds in the final Forge compiler command and 3.775 seconds outside it; the LLVM control spends 0.629 and 3.451 seconds. Every edit still replays 150 cached deferred expansions. Release reverts execute **zero command actions**, yet take 4.089/4.312 seconds with LLVM/Forge. This directly shows a remaining surrounding-work floor. Outside-compiler time includes graph work, other actions, validation and cache handling; it must not all be attributed to one subsystem.

The verified host-routing, parallelism and reuse differences identify concrete integration gaps. This experiment does not apportion the cold-build gap among them; doing that needs controlled ablations. Faster backend code generation alone does not remove Struo's replay and validation work.

## Correctness and limitations

All 144 timed and 48 smoke artifacts pass exact expected version output and help checks. The executable changes use two distinct prefixes; the library change adds a visible version suffix; reverts restore the original output. These are semantic correctness checks, not merely successful compiler exits.

Two smoke setup attempts failed before measurement and remain retained: the initial 4 GiB action budget could not admit the configured build-script reservation alongside graph state, and a later harness revision pinned native compiler paths but omitted Struo's PATH/toolchain pin. The final harness raises both Forge and Struo budgets to 6 GiB and pins all compiler discovery paths. The initial traced smoke also waited on a detached tracker; final traced cold smoke builds disable that tracker. No measured observations were discarded for these corrections. The setup mismatch is evidence about this smoke attempt, not about the older benchmark's compiler identity.

No upstream Helix test suite, editor interaction, full-debug build, runtime-performance comparison, binary-size comparison, other OS/architecture or shared-cache/network matrix ran. Equal requested opt-levels do not imply equal generated-code quality. The earlier correctness fixture is separate evidence, not rerun or relabeled here. Tool defaults and host/target graph differences prevent describing this as an isolated LLVM-versus-Forge compiler benchmark.

## Decision

The published Forge CLI has a real cold-build and release-edit advantage on this workload, with a first-development-edit and shared-library-development-edit cost. The existing Struo integration does not deliver its cold-build benefit. Keep the integration experimental and LLVM as the default; do not announce a Struo speedup from these results. Next work should align supported host routing and budgeted compiler parallelism, then reduce deferred replay overhead with correctness checks intact and repeat the comparison.

Only benchmark harnesses, evidence and the benchmark index changed in this follow-up. Nothing was committed, pushed, released or announced.

## Evidence

- [measure-metadata.json](measure-metadata.json), [smoke-metadata.json](smoke-metadata.json), [Forge release manifest](forge-manifest.json), checksums, [Struo source patch](struo-source.patch), and the retained new codegen module/test: pinned identity and dirty source.
- [compare.py](compare.py), [struo.toml](struo.toml), [setup.patch](setup.patch): workload, cache reset policy and exact semantic edits.
- [timings.json](timings.json), [summary.json](summary.json), [phases.json](phases.json), [phase-summary.json](phase-summary.json), [paired-ratios.json](paired-ratios.json): all observations and derived comparisons.
- [analyze.py](analyze.py), [audit.py](audit.py), [compiler-audit.json](compiler-audit.json), [compiler-invocations.json](compiler-invocations.json): regeneration and compiler contract checks.
- [cargo-edit-probe.py](cargo-edit-probe.py) and [probe observations](cargo-edit-probe/observations.json): separate untimed release-edit diagnostic, with verbose logs retained in the probe archive.
- Raw and smoke archives retain commands, edits, stdout/stderr, session logs, exact artifact validations and compiler traces, including failed setup attempts. Archive checksums are retained alongside them.
