# Cargo resolution: Cargo, Struo, and Bazel with crate_universe

This experiment measures how long each tool takes to get from a Cargo
workspace to built crates when dependency resolution is part of the work. It
builds every library and binary of two workspaces,
[tracing](https://github.com/tokio-rs/tracing) and
[regex](https://github.com/rust-lang/regex), with Cargo, Struo, and Bazel 9.3.3
with rules_rust 0.75.0's `crate_universe`. Results live in [`runs/`](runs/);
each run directory keeps its raw samples, metadata, and a README with the
numbers and caveats.

## Tools

| Tool | Command | Resolution | Shared cache |
| --- | --- | --- | --- |
| `cargo` | `cargo build --workspace --locked` | Cargo, from `Cargo.lock` | none |
| `cargo-ci` | same, with `CARGO_INCREMENTAL=0` | Cargo, from `Cargo.lock` | none |
| `cargo-registry` | same, with a warm `CARGO_HOME` from an earlier build | Cargo, from `Cargo.lock` | none (local registry only) |
| `struo` | `struo build cargo` | Struo's own resolver, from `Cargo.lock` and the sparse index | S3 (versitygw 1.12.0) |
| `struo-previous` | same command, with an earlier Struo build | same | cold scenario only |
| `bazel-resolve` | `bazel build //...` without `MODULE.bazel.lock` | `crate_universe` runs Cargo inside its module extension | cold scenario only |
| `bazel-locked` | `bazel build //...` with a valid committed `MODULE.bazel.lock` | skipped; the lockfile carries the extension's result | bazel-remote 2.6.2 over gRPC |
| `bazel-locked-repos` | same, plus a repository cache holding every crate archive from an earlier build | skipped | bazel-remote 2.6.2 over gRPC |

All three compile with rustc 1.100.1 and each project's dev profile: tracing
with Cargo's defaults, regex with `opt-level = 3`. Bazel builds regex with
`--compilation_mode=opt`, and both projects with `-Cdebuginfo=2`, Cargo's dev
default. Other settings follow each tool's defaults, so codegen units,
incremental compilation, and the linker are not identical across tools.

## Ports

Neither project commits a `Cargo.lock`. [`lockfiles/`](lockfiles/) holds the
one generated for this experiment, and every tool builds from it.

[`bazel/generate.py`](bazel/generate.py) writes a `BUILD.bazel` per workspace
member with the features and normal dependencies `cargo build --workspace`
selects, read from `cargo tree -e normal`; `cargo metadata` alone would fold
in features that only dev-dependencies enable. External crates come from
`crate.from_cargo` pointed at `Cargo.lock` and the member manifests.

`crate_universe` rewrites `Cargo.lock` after recording its digest, so the
`MODULE.bazel.lock` its first evaluation writes is already stale and every
later build would resolve again. [`prepare.sh`](prepare.sh) evaluates the
extension a second time and checks with `--lockfile_mode=error` that the
locked variant really skips resolution.

## What every run starts with

- **Toolchains and helpers are warm for every tool.** rustc is installed for
  Cargo and Struo. Bazel's repository cache holds rules_rust, the Rust
  toolchain archives, and `cargo-bazel`, and its disk cache holds rules_rust's
  own helper binaries, all built by a throwaway probe workspace that shares no
  crate with either project. Bazel starts its server inside the timer.
- **Crates are cold unless the scenario says otherwise.** Cargo starts with an
  empty `CARGO_HOME` and Struo with empty caches, both fetching from
  crates.io. Bazel fetches crate archives from crates.io too.

## Scenarios

- **`cold`:** a fresh copy of the checkout with empty local state. Every tool
  resolves (or reads its lockfile), downloads what it needs from crates.io,
  and compiles. Tool order rotates across rounds.
- **`remote`:** one untimed build per tool seeds its shared cache from a
  checkout at another path. Each timed round builds a fresh checkout with
  empty local state, reaching the shared cache through
  [`tcp-delay.mjs`](../head-start/rust-analyzer/tcp-delay.mjs) at the
  `same-region` profile (2 ms round trip, 5 Gbit/s). Cargo has no shared
  cache; `cargo-registry` keeps the registry an earlier build downloaded, as a
  CI cache of `~/.cargo` would.
- **`remote-manifest`:** the same as `remote`, after appending a comment to
  one member's `Cargo.toml` (`tracing-core` or `regex-syntax`). Dependencies
  don't change, but every tool sees a changed manifest.

For regex, each build's `regex-cli` runs one search, and its output, without
the timing lines, is hashed into the sample to compare what each tool built.
tracing builds only libraries.

Crate counts come from the tools' own state: `.crate` files in
`CARGO_HOME`, crate repositories under Bazel's `external/`, and archive
downloads that missed the cache in Struo's session log.

## Reproduce

Needs rustc and cargo 1.100.1, bazelisk, bazel-remote 2.6.2, versitygw 1.12.0,
node, and python3, plus about 6 GB of free disk.

```sh
benchmarks/cargo-resolution/prepare.sh
STRUO_SOURCE_REVISION=<commit> STRUO_BUILD_ORIGIN='<how it was built>' \
  python3 benchmarks/cargo-resolution/run.py <new-run-dir> --struo /path/to/struo --rounds 5
python3 benchmarks/cargo-resolution/summarize.py <new-run-dir>
```
