# rust-analyzer: Struo, Cargo, sccache, Bazel, Buck2, and Subrosa

This experiment builds the [rust-analyzer](https://github.com/rust-lang/rust-analyzer)
binary at a pinned revision (`271bcc0ad9d89541511fbd9288e8a613b53bafc5`) with
six build systems on one machine, timing cold builds, local incremental edits,
second worktrees, and fresh cross-checkout restores from a remote cache. Results live in
[`runs/`](runs/); each run directory has its own README with exact numbers,
provenance, validation evidence, and limitations.

## Tools and how each builds rust-analyzer

| Tool | Build | Local incremental state | Remote cache | Port |
| --- | --- | --- | --- | --- |
| Cargo (`cargo`) | `cargo build --locked -p rust-analyzer --bin rust-analyzer` | native default (`CARGO_INCREMENTAL=1`) | none | the project's own manifests |
| Cargo CI (`cargo-ci`) | same command with `CARGO_INCREMENTAL=0` | off (stateless CI cold baseline) | none | the project's own manifests |
| Cargo + sccache (`sccache`) | same command with `RUSTC_WRAPPER=sccache` and `CARGO_INCREMENTAL=0` | off (required by sccache for workspace crates) | Redis 7.0 | none |
| Bazel (`bazel`) | `bazel build //:rust-analyzer` (Bazel 9.3.3 + rules_rust 0.75.0) | Bazel output base | bazel-remote 2.6.2 over gRPC | [`bazel/generate.py`](bazel/generate.py) writes BUILD files for the 35 workspace crates; `crate_universe` reads `Cargo.lock` for the rest |
| Buck2 (`buck2`) | `buck2 build //:rust-analyzer` (Buck2 2026-07-15 + reindeer) | Buck2 `buck-out` | bazel-remote 2.6.2 over gRPC | reindeer vendors and buckifies the registry crates; [`buck2/generate.py`](buck2/generate.py) writes the workspace crates |
| Subrosa (`subrosa`) | `sr build --locked -p rust-analyzer --kind bin` (Subrosa 0.2.0) | native default (machine-wide store + per-crate incremental state) | excluded (requires Landlock ABI 3+ on Linux and shares release libraries only, not binaries/proc-macros/build-scripts) | none; Subrosa reads the Cargo manifests |
| Subrosa CI (`subrosa-ci`) | same command with `CI=true` | off (stateless CI cold baseline) | excluded (see above) | none; Subrosa reads the Cargo manifests |
| Struo (`struo`) | `struo build cargo_rust_analyzer_bin_rust_analyzer` | off (default zero-config native Cargo graph) | S3 on versitygw 1.12.0 | none; Struo reads the Cargo manifests |
| Struo stateful (`struo-stateful`) | same command with `local_execution_state(enabled = True)` in `struo.star` | on (both cold and incremental runs measured openly) | none | `struo.star` opt-in only |

All builds compile with the same `rustc 1.100.1` and rust-analyzer's dev
profile: `debug = 1`, and `opt-level = 3` for the eight packages the profile
names. Every timed build produces a binary whose `--version` and `parse` output
SHA-256 are checked after the timer stops.

Ports keep each tool's defaults, with these exceptions, each needed to build
or to make the comparison possible:

- **Bazel:** the Rust toolchain repository pins its official checksums so
  Bazel can reuse it across output bases. `rules_rust`'s `pipelined_compilation`
  stays off: turned on, it fails to link the binary (`crate test_utils
  required to be available in rlib format`). Bazel builds in its default
  sandbox, and its binary reports no commit hash because the build script
  cannot see `.git` there.
- **Buck2:** reindeer runs every registry build script, as Cargo does
  ([`buck2/fixups`](buck2/fixups)), and lists files that crates `include!`.
  Three macOS-only requirements are narrowed to the versions in `Cargo.lock`,
  because reindeer's resolver rejects broad ranges. `buck2.defer_write_actions`
  is on so `buck2 clean --stale` can remove superseded outputs between edits.
  Remote-cache runs enable `buck2.default_allow_cache_upload`, without which
  Buck2's Rust rules upload nothing.
- **sccache:** `CARGO_INCREMENTAL=0` is set, as sccache requires to cache
  workspace crates.

## Scenarios

- **Cold (`cold`):** a fresh copy of the checkout with no build outputs, local
  caches, or running daemons. Toolchains and dependency sources are already
  present for every tool (Cargo's registry for Cargo, sccache, and Struo;
  Bazel's repository cache; Buck2's vendored crates). Bazel and Buck2 start
  their servers inside the timer. Tool order rotates across rounds. Both
  default Cargo (`CARGO_INCREMENTAL=1`) and CI Cargo (`CARGO_INCREMENTAL=0`),
  as well as default Struo and `struo-stateful`, are timed in the same
  interleaved run so no cold-vs-incremental tradeoff is hidden.
- **Remote cache (`remote`):** one untimed build seeds the cache server, and
  each timed round restores into a fresh checkout with empty local state behind
  the delay proxy. Bazel, Buck2, and Struo seed and restore with distinct
  `HOME` and `CARGO_HOME` directories at a fixed CI-style checkout path (like
  `/home/runner/work/<repo>/<repo>`), because `rust-analyzer`'s
  `crates/test-utils/src/lib.rs` compiles `env!("CARGO_MANIFEST_DIR")`, which
  Cargo and Struo set to the absolute path (whereas Bazel and Buck2 pass a
  relative path). `sccache` keeps the same `CARGO_HOME` as well, because Cargo
  passes absolute `$CARGO_HOME` paths to `rustc` and `sccache` gets 0/205 hits
  when `CARGO_HOME` differs. Cargo has no remote cache, so its cold builds
  (`cargo` and `cargo-ci`) stand in as references.
- **Remote cache + leaf edit (`remote-leaf`):** same remote cache isolation as
  `remote`, plus a fresh uncached public function appended to
  `crates/rust-analyzer/src/lib.rs` on each round. Unchanged dependencies
  restore from the remote cache while the edited leaf crate compiles and links
  fresh. Both `cargo` and `cargo-ci` also run this scenario without a remote
  cache.
- **Second worktree (`worktree-fresh`, `worktree-leaf`):** compares Cargo
  (separate `target/`), Subrosa (shared `SUBROSA_STORE`), and Struo (shared
  local CAS under `$XDG_CACHE_HOME/struo`) when building a second fresh
  checkout at a **different checkout path** (`active/wt-fresh-r<round>` and
  `active/wt-leaf-r<round>`), measuring cross-checkout local reuse directly.
- **Incremental (`incremental-leaf`, `incremental-core`):** after a recorded
  initial build (`incremental-initial`), successive edits append a new public
  function so crate metadata changes and dependents rebuild. Edits alternate
  between `crates/rust-analyzer/src/lib.rs` (leaf) and `crates/stdx/src/lib.rs`
  (core, depended on by most of the workspace), keeping each tool's own state
  and daemons. Buck2 runs leaf edits only because rebuilding after a core edit
  exceeds the orb's free disk space; Subrosa also ran leaf-only in the
  companion incremental run after hitting its `SR5020` 2 GiB free-disk floor
  on core edit 9.

Cache servers run on the same host behind [`tcp-delay.mjs`](tcp-delay.mjs), a
protocol-neutral TCP proxy that delays each direction by half the configured
RTT, charges one round trip per new connection, and shapes throughput to the
configured bandwidth. Each tool gets its own proxy log (`proxy-<tool>-<server>.json`),
and per-run byte and connection deltas are recorded in `samples.jsonl`. The
default network profile is `same-region` (`2 ms` RTT, `5000 Mbit/s`), matching
the Head Start CI runner profile in [`../AGENTS.md`](../AGENTS.md).

Struo's `http_cache` provider (including `struo cache serve`) cannot be used
here because Cargo builds publish immutable action results that require atomic
conditional creation; S3 object storage (`versitygw`) supports it natively.

## Reproduce

Needs `rustc` and `cargo` 1.100.1, `sccache`, `bazelisk`, `buck2`, `reindeer`,
`sr` (Subrosa 0.2.0), `redis-server`, `bazel-remote`, `versitygw`, and `node`
on `PATH`, plus roughly 12 GB of free disk across work and store directories.

```sh
WORK=/home/user/bench/work benchmarks/head-start/rust-analyzer/prepare.sh
STRUO_SOURCE_REVISION=<commit> STRUO_BUILD_ORIGIN='<release asset or build command>' \
  python3 benchmarks/head-start/rust-analyzer/run.py <new-results-dir> \
  --struo /absolute/path/to/struo --rounds 5 --profile same-region --rtt-ms 2 --mbits 5000
python3 benchmarks/head-start/rust-analyzer/summarize.py <new-results-dir>
```

Run `python3 benchmarks/head-start/rust-analyzer/run.py --help` to see all
configurable paths and flags.
