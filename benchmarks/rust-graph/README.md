# Four-tool Rust graph benchmark

This Linux benchmark compiles a generated Rust workspace with Struo, Cargo,
Bazel and Buck2 using the same host `rustc`. The default graph has a binary,
24 libraries that the binary calls, and one shared library below them. It
isolates build orchestration on small crates; it is not a substitute for a
production Rust workspace benchmark.

## Cold builds spend 123 ms less before rustc

The declaration-only prelude candidate brought cold wall time from 469.3 to
327.3 ms at the median and won all 20 pairs against the prior Struo build.
The median paired ratio was 0.725. Cargo and Buck2 still won all 20 pairs.

| Tool | Median | Exploratory p95 |
| --- | ---: | ---: |
| Struo before | 469.3 ms | 497.3 ms |
| Struo candidate | 327.3 ms | 355.1 ms |
| Cargo | 160.3 ms | 184.7 ms |
| Buck2 | 238.6 ms | 270.0 ms |

Across 20 cold build logs per Struo binary, median time from session start
to the first `rustc` spawn fell from 274.1 to 151.0 ms. The interval from
schema evaluation to resource setup fell from 176.5 to 48.5 ms. Both Struo
binaries ran 26 compiler commands per build and wrote byte-identical schema
cache records in every pair. All 80 builds produced the expected executable
output. This run used the same pinned toolchain and unpublished release build
settings as below, four jobs and a 3 GiB Struo budget. The baseline includes
the first-edit improvement below. Bazel was outside this cold-only run.

```sh
mise exec -- python3 benchmarks/rust-graph/run.py target/release/struo /tmp/rust-graph-cold \
  --baseline /path/to/old/struo --cold-only --runs 20 --struo-memory 3GiB
```

## Struo cut the first edit by 31 ms

The unpublished candidate won every pair against Bazel. It also beat Cargo and
Buck2 on every no-op and revert. Cargo and Buck2 still won every cold build and
source edit. Times are wall-clock medians in milliseconds, from 20 rounds.

| Case | Struo before | Struo candidate | Cargo | Bazel | Buck2 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Cold | 421.6 | 416.8 | 130.6 | 5,055.9 | 203.8 |
| No-op | 12.1 | 10.7 | 21.5 | 123.3 | 13.6 |
| Leaf edit | 95.5 | 64.5 | 50.0 | 97.8 | 49.1 |
| Core edit | 168.5 | 165.3 | 130.2 | 190.2 | 135.1 |
| Revert | 42.9 | 40.2 | 131.4 | 190.3 | 135.4 |

The candidate saves the scoped schemas while compiling the prelude. The first
edit reads that record instead of evaluating the prelude for schemas again.
The candidate won all 20 leaf-edit pairs against the baseline, with a median
paired ratio of 0.691. In a checked pair both binaries persisted byte-identical
schema records and ran one `rustc` command for the leaf edit. All 500 commands
in the paired run produced the expected executable output.

The baseline source was `e1e3a13295da07ee21474e5fdb8c7775cfd8804f`. Both
Struo binaries used the same locked release build with
`CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16`.
The host was Linux x86-64 on 16 logical AMD EPYC CPUs. The tools were
Rust/Cargo 1.100.1, Bazel 9.3.3 and Buck2 2026-07-14. The cold Bazel
time includes JVM/server startup and should not be read as compile time.

At 2 GiB, the Struo logs showed at most three live compilers in the checked
pair. A separate five-round control at 3 GiB reached four in all five rounds.
Its core edit still took 165.3 ms at the median, versus 139.4 ms for Cargo
and 147.1 ms for Buck2 in those rounds. The memory budget alone does not
explain the gap.

## Reproduce the comparison

```sh
mise exec -- cargo build --release --locked --bin struo
mise exec -- python3 benchmarks/rust-graph/run.py target/release/struo /tmp/rust-graph-smoke --runs 1 --width 4
mise exec -- python3 benchmarks/rust-graph/run.py target/release/struo /tmp/rust-graph-run --runs 20
```

Use a new output directory each time. To measure a Struo change, copy the
baseline executable before rebuilding, then pass `--baseline /path/to/old/struo`.
Both Struo binaries run against separate copies of the same workspace in each
round. Run on an otherwise idle host. The script retains the raw samples,
commands, versions, executable fingerprints, and build logs in the run directory.

Each round executes five cases in sequence, rotating tool order:

| Case | What changes |
| --- | --- |
| Cold | A new checkout, empty build state, and a new daemon where applicable. Bazelisk download and Bazel installation happen before timing. |
| No-op | Nothing; build immediately against existing outputs and warm daemons. |
| Leaf edit | Change a constant in the root binary. No library source changes. |
| Core edit | Change the shared library's return value, leaving the preceding root edit in place. |
| Revert | Restore both sources byte for byte, leaving each tool's local state in place. |

After each build the driver runs the binary and checks the expected number.
The core edit changes the result through every intermediate library. Timing
covers only the build command, excluding edits and execution of the result.
All rounds use separate workspaces and local action state, with no remote cache.
Bazel shares installation and repository download state across rounds. The two
Bazel and Buck2 rules call `rustc` directly, rather than using `rules_rust` or
the Buck2 Rust prelude. Cargo and Struo use the Cargo workspace; compiler
incremental state is disabled and optimization and debug info are off. Bazel and
Buck2 build libraries in a single link-emitting action; normal metadata and
artifact handling for Cargo and Struo are part of their measured work.
The default limit is four jobs for all tools, with a 2 GiB Struo memory budget;
this is not a comparison of memory consumption.

Compare medians and paired wins, and treat the p95 at 20 samples as exploratory.
A result on this graph only supports claims about the measured cases, compiler
settings and rule implementations. Use the [Helix benchmark](../head-start/helix/README.md)
for production Cargo comparisons with incremental compilation enabled.

## Reproduce the embedded-schema prototype

Use the same checkout and toolchain for both builds. The first build evaluates
the built-in prelude and writes its normal schema-cache record. The second embeds
that record, prefixed with the raw SHA-256 of the composed prelude. Use only a
record you generated with the first binary on the same host. This is an opt-in
build experiment; normal builds do not need a snapshot.

```sh
set -e
work=$(mktemp -d)
mkdir "$work/empty"
unset STRUO_PRECOMPUTED_SCHEMAS
export CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
mise exec -- cargo build --release --locked --bin struo --message-format=json > "$work/build.jsonl"
prelude_out=$(jq -er 'select(.reason == "build-script-executed" and
  (.package_id | contains("/crates/struo-frontend#"))) | .out_dir' "$work/build.jsonl")
cp target/release/struo "$work/before"
XDG_CACHE_HOME="$work/seed" XDG_STATE_HOME="$work/state" XDG_CONFIG_HOME="$work/config" \
  "$work/before" -C "$work/empty" --format json query schema rust_binary > /dev/null
{
  openssl dgst -sha256 -binary "$prelude_out/prelude_source.star"
  cat "$work/seed/struo/schemas/"*
} > "$work/schema-snapshot.bin"
STRUO_PRECOMPUTED_SCHEMAS="$work/schema-snapshot.bin" \
  mise exec -- cargo build --release --locked --bin struo
mise exec -- python3 benchmarks/rust-graph/run.py target/release/struo "$work/results" \
  --baseline "$work/before" --cold-only --runs 20 --struo-memory 3GiB
```
