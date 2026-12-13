# Cargo resolution, unreleased Struo `main` at 0a9226d1 (2026-12-13)

Unpublished build: Struo `main` at `0a9226d157c2ce6ff50ba7e1a830592705d90832`,
the first commit with per-part Cargo resolution and remotely cached resolution
steps, built with `cargo build --release -p struo-cli --bin struo`.
`struo-previous` is `main` at `55670758baf306b0af3b883ee199df153da05340`, just
before those commits, and runs in the cold scenario only. Binary checksums,
tool versions, and host details are in [`meta.json`](meta.json); every timed
build is a line in [`samples.jsonl`](samples.jsonl). Build logs, Struo session
logs, and proxy counters are in `raw.tar.gz`; extract it here before running
`summarize.py`, which reads the session logs for the overlap table.

- **Host:** 16-CPU AMD EPYC Linux orb, 15.6 GiB RAM, Linux 6.1.
- **Tools:** rustc and cargo 1.100.1, Bazel 9.3.3 (bazelisk 1.29.0) with
  rules_rust 0.75.0, bazel-remote 2.6.2, versitygw 1.12.0, node 26.10.0.
- **Shared cache network:** `same-region` (2 ms round trip, 5 Gbit/s).
- **Rounds:** 5, tool order rotating each round. Every build exited 0.

## Results (medians of 5 rounds, min to max in parentheses)

### Cold: empty caches, crates downloaded from crates.io

| Tool | tracing | regex | Archives downloaded (tracing / regex) |
| --- | ---: | ---: | ---: |
| `cargo` | 7.00 s (4.71 to 9.23) | 14.46 s (11.12 to 15.62) | 63 / 26 |
| `cargo-ci` | **5.90 s** (4.74 to 8.24) | **12.76 s** (10.14 to 14.93) | 63 / 26 |
| `struo` | 6.67 s (5.62 to 11.42) | 14.47 s (10.18 to 18.43) | 76 / 26 |
| `struo-previous` | 6.29 s (5.05 to 8.27) | 14.88 s (11.31 to 16.04) | 214 / 36 |
| `bazel-resolve` | 31.33 s (27.19 to 39.02) | 22.47 s (20.37 to 30.03) | 55 / 26 |
| `bazel-locked` | 21.62 s (17.06 to 22.74) | 20.78 s (14.81 to 22.65) | 55 / 26 |

Bazel's count is crate repositories it fetched; Cargo's is `.crate` files in
`CARGO_HOME`; Struo's is archive downloads that missed its cache. Struo read
276 (tracing) and 47 (regex) registry index entries in every cold build, as
did `struo-previous`.

Overlap of compiles with downloads in Struo's cold builds, from the session
logs (`summarize.py` prints the per-round table):

| | First rustc | rustc started before the last archive download |
| --- | ---: | ---: |
| tracing, `struo` | 1.41 to 2.27 s | 2 to 8 |
| tracing, `struo-previous` | 1.66 to 2.11 s | 1 to 5 |
| regex, `struo` | 0.30 to 0.83 s | 12 to 15 |
| regex, `struo-previous` | 0.41 to 1.03 s | 0 to 6 |

### Fresh checkout at another path, warm shared cache

| Tool | tracing | regex | Shared cache download (tracing / regex) |
| --- | ---: | ---: | ---: |
| `cargo-registry` | 4.90 s (4.52 to 5.16) | 15.37 s (15.26 to 15.90) | none |
| `struo` | **1.08 s** (1.00 to 2.26) | **0.53 s** (0.51 to 0.62) | 56.6 / 93.6 MB |
| `bazel-locked` | 7.23 s (5.20 to 9.59) | 5.51 s (5.49 to 5.66) | 39.7 / 170.1 MB |
| `bazel-locked-repos` | 5.09 s (4.80 to 5.90) | 5.40 s (5.26 to 5.68) | 39.7 / 170.1 MB |

Struo made 0 registry index requests and downloaded 0 crate archives in every
round. Bazel fetched 55 (tracing) and 26 (regex) crate repositories in every
round, from crates.io or, for `bazel-locked-repos`, its repository cache.

### Manifest edit: a comment appended to `tracing-core/Cargo.toml` or `regex-syntax/Cargo.toml`

| Tool | tracing | regex |
| --- | ---: | ---: |
| `cargo-registry` | 3.74 s (3.52 to 4.07) | 16.13 s (9.03 to 32.03) |
| `struo` | **2.37 s** (2.18 to 2.44) | **0.90 s** (0.87 to 2.11) |
| `bazel-locked` | 7.72 s (5.57 to 8.44) | 6.47 s (5.57 to 17.58) |
| `bazel-locked-repos` | 7.08 s (5.23 to 8.16) | 7.91 s (3.74 to 13.53) |

Struo again made 0 registry index requests and downloaded 0 archives. A
separate profiled `bazel build --nobuild` of the edited tracing checkout, with
a fresh output base, showed `crate_universe`'s extension evaluated again for
3.4 s and `MODULE.bazel.lock` rewritten; the unedited checkout only checked
the lockfile. `--lockfile_mode=error` on the edited checkout fails with
"file info or contents of @@//tracing-core/Cargo.toml changed".

## Caveats

- **Where Struo loses:** cold builds are 13% slower than `cargo-ci` on both
  projects, and tie default `cargo`. On tracing, Struo downloads 13 more
  archives than Cargo for the same build; the cause is not identified.
- **Per-part resolution did not change cold wall time** on either project:
  `struo` and `struo-previous` overlap within noise. Archives arrive within
  about two seconds here, so starting compiles earlier has little to win.
- **The orb was noisy:** ranges span up to 2x within a tool (regex
  `cargo-registry` manifest edit: 9.03 to 32.03 s). Compare medians loosely.
- **Bazel ports are generated, not upstream.** [`../../bazel/generate.py`](../../bazel/generate.py)
  writes them from `cargo tree`; they build every workspace library and binary
  but differ from Cargo in defaults such as codegen units and sandboxing.
  Bazel starts its server inside the timer. Its rules_rust helper binaries
  come from a warm disk cache in every run. rules_rs was not measured.
- **Correctness:** this run's regex-cli check hashed output that includes
  phase timings, so its `check` field differs in every sample and proves
  nothing beyond exit 0. The companion run
  [`../2026-12-13-main-0a9226d1-validation/`](../2026-12-13-main-0a9226d1-validation/)
  repeats every scenario once on regex with the fixed check.
- tracing builds only libraries, so it has no binary to check.
- Cargo has no shared cache: `cargo-registry` keeps a warm `CARGO_HOME` and
  compiles everything, as a CI cache of `~/.cargo` would.
