# Cargo source and compiler-lifetime diagnostic

Struo still spends about 3.5–4 seconds before starting the root compiler and about 1 second after it exits on this Codex edit sequence. The root compiler itself takes about 14 seconds, including 9–10 seconds in LLD. Removing graph overhead alone would not deliver a 5× edit speedup at these compiler/linker costs.

This is an unpublished, instrumented diagnostic of the root Codex CLI, with three alternating Cargo/Struo pairs. Keep it separate from the [six-round incremental comparison](../2026-12-15-6a1c3bc8-input-groups-incremental/README.md), where Struo's median was 8.84% slower. Neither experiment establishes performance across Rust projects.

## Pinned inputs and reproduction

- Codex: [openai/codex at 6837a0f91427b6e31a8b360befacdab0552bbc36](https://github.com/openai/codex/tree/6837a0f91427b6e31a8b360befacdab0552bbc36), root `codex` executable.
- Struo: `6a1c3bc8be65c7d6c7465612281adfdc74c0e3cd` plus [source.patch](source.patch), SHA-256 `ea706b0ee68b2536f290253ad74ca25c576d07b3eb73f8fdd32c5350d61001e7`. This includes the shared-input-group optimization and earlier tracker/compiler-state fixes.
- Struo executable SHA-256: `092987b8738976dd180a32a1c36e4db3e5efa91f28d417cec06d2a34c08a1a77`. Build provenance is shared with the preceding six-round comparison.
- Rust and Cargo: 1.99.1; Cargo source revision [5f94df4789f005f9a352888e8355ffc645b7ed0e](https://github.com/rust-lang/cargo/tree/5f94df4789f005f9a352888e8355ffc645b7ed0e). The inspected clone was clean at that revision.
- Host: Linux x86-64, 16 logical CPUs, about 31 GiB RAM, physical ext4 workload storage, no swap. Source-build tooling occupies about 5.6 GiB of memory-backed storage. Host/page-cache effects can influence linker durations.
- Cargo keeps its native incremental state. Struo uses opt-in managed incremental state with a 2 GiB budget and a 4 GiB local-cache budget. Cache collection runs between rounds, outside the build timer; [maintenance.jsonl](maintenance.jsonl) retains its cost.

The [executed wrapper](trace-driver.py) replaces the process observer in the [retained warm-edit harness](run.py). It samples process lifetimes and executable transitions every 100 ms. From a disposable Struo checkout, ensure `benchmarks/codex/warm-edit.py` matches the retained `run.py`, then run from the repository root:

```sh
PYTHONDONTWRITEBYTECODE=1 taskset -c 0-15 python3 \
  benchmarks/codex/runs/2026-12-15-6a1c3bc8-cargo-source-diagnostic/trace-driver.py \
  /absolute/path/to/clean-codex-reference \
  /absolute/path/to/prepared-warm-state \
  /absolute/path/to/new-results \
  --struo /absolute/path/to/struo-input-groups \
  --source /absolute/path/to/struo-source \
  --rust-bin /absolute/path/to/rust-1.99.1/bin \
  --variants cargo incremental --reuse-scratch --rounds 3 \
  --cache-max-size 4GiB --state-max-size 2GiB
```

The original run reused prepared workload state. Seeding and restore controls remain outside the warm measurements. The harness records unique `black_box` edits in the CLI entry point, checks changed artifacts and requires Struo's edited root action to miss the cache.

## Results

Durations below are seconds. The linker column is a subset of the root compiler column; do not add them. The before-root column includes other compilation, when present.

| Pair | Tool | Total | Before root rustc | Root rustc, including linker | After root rustc | Linker subset |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| 1 | Cargo | 19.393 | 2.723 | 16.345 | 0.326 | 10.891 |
| 1 | Struo, managed incremental | 19.290 | 4.052 | 14.219 | 1.019 | 9.640 |
| 2 | Cargo | 19.159 | 3.535 | 15.349 | 0.275 | 9.788 |
| 2 | Struo, managed incremental | 18.685 | 3.633 | 14.080 | 0.973 | 9.710 |
| 3 | Cargo | 17.171 | 3.028 | 13.869 | 0.274 | 9.322 |
| 3 | Struo, managed incremental | 18.388 | 3.539 | 13.853 | 0.997 | 9.176 |

With three observations per tool, Cargo's total median is 19.159 seconds, range 17.171–19.393. Struo's is 18.685 seconds, range 18.388–19.290. These instrumented observations show variability; they do not replace the preceding six-round loss or establish parity. The 100 ms observer can miss short-lived processes and final CPU ticks. No tail-latency claim follows from three observations.

## Cargo already avoids much of the local bookkeeping

The inspected Cargo revision uses persisted fingerprints, dep-info and filesystem timestamps for default freshness checks. It excludes registry/git source files from normal source-mtime tracking. See its [fingerprint implementation](https://github.com/rust-lang/cargo/blob/5f94df4789f005f9a352888e8355ffc645b7ed0e/src/compiler/fingerprint/mod.rs#L178-L260).

Cargo passes a persistent `-C incremental` directory to rustc and publishes root outputs through `link_or_copy`. See [incremental setup](https://github.com/rust-lang/cargo/blob/5f94df4789f005f9a352888e8355ffc645b7ed0e/src/compiler/mod.rs#L1920-L1935) and [output publication](https://github.com/rust-lang/cargo/blob/5f94df4789f005f9a352888e8355ffc645b7ed0e/src/compiler/mod.rs#L675-L700). Struo also retains incremental compiler state in the measured mode, but captures outputs into its content-addressed cache and revalidates inputs. Its large-file capture path uses budgeted fast zstd compression, despite the helper's `uncompressed` name. It is not equivalent to Cargo's local output-publication path.

Cargo compiles both `codex_cli` and `codex` for each sampled edit. Struo compiles only `codex`. A separate verbose Cargo probe confirms why: Codex's [CLI build script](https://github.com/openai/codex/blob/6837a0f91427b6e31a8b360befacdab0552bbc36/codex-rs/cli/build.rs) declares no rerun inputs. Cargo therefore uses package-wide build-script freshness. The trace names the edited `src/main.rs` in `PrecalculatedComponentsChanged`, then records `UnitDependencyInfoChanged` for both library and binary. The library compiler consumes about 1.7–2.5 seconds before the root compiler in these samples. This is Cargo's conservative default, not a demonstrated Cargo correctness bug.

## The next targets are graph validation, output capture and linking

Struo's pre-compiler work and post-compiler capture leave several seconds to investigate. The separate input-group profiles already identify inherited-input traversal as one contributor, but these phase boundaries do not attribute the entire pre-compiler interval to that traversal.

A 5× improvement over a 17–19 second Cargo edit means roughly 3–4 seconds end to end. In these observations, Struo spends about 14 seconds inside the root compiler alone. Reaching that target requires reducing or avoiding compiler/linker time as well as engine overhead. The measured 9–10 second linker interval is a target for investigation, not a universal lower bound: storage, page-cache state and linking strategy can change it. This experiment does not test an alternative linker or establish that 5× is impossible.

## Correctness and retained evidence

The harness checked binary markers, changed hashes and successful `--version` output, then restored the source and rebuilt after removing the final executable. The compiler audit checks matching root cfgs and direct dependency names and retains codegen flags, including incremental directories. These checks do not establish full semantic equivalence or replace Codex's test suite.

- [Metadata](meta.json), [samples](samples.jsonl), [summary](summary.json), [validations](validations.jsonl), [driver log](driver.log) and [compiler audit](compiler-audit.json). After extracting the raw archive and copying the metadata, samples, validations and maintenance files alongside it, run `python3 audit.py /absolute/path/to/extracted-data` with the retained [audit script](audit.py) to regenerate that audit.
- [Phase table](phases.json) and its [summarizer](summarize.py). Extract `raw.tar.gz` into a new scratch directory, copy `samples.jsonl` there, then run `python3 summarize.py /absolute/path/to/extracted-data` to regenerate the phase table.
- [Raw process observations, compiler arguments and Struo logs](raw.tar.gz).
- [Cargo dirty-reason probe](cargo-dirty-reason.tar.gz), including the command, source edit, verbose fingerprint trace and successful restore.
- [Initial observer evidence](initial-observer.tar.gz). That observer missed one helper-to-rustc executable transition. Its phase observations are incomplete and do not contribute to the table above. The corrected observer tracks executable transitions within a PID; all six measured builds contain the expected root compiler and linker records.
- [Archive checksums](archives.sha256). Each archive was compared against its original files after creation.
