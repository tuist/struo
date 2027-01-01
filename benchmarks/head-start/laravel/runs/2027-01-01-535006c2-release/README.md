# Laravel Rust: Cargo, cached Cargo and Struo 4.11.0

**After a fresh clone and a small edit to the facade crate, Struo 4.11.0 with a filled remote cache built Laravel Rust in 10.1 seconds. Cargo took 39.0 seconds without a cache, 20.1 with restored dependencies and 20.2 with sccache.** A [later run](../2027-01-01-535006c2-both-caches/README.md) with both took 14.6. That edit is the best case. After an edit to `crates/core`, Cargo with restored dependencies was 6.3 seconds faster than Struo. Without a cache, Struo showed no clear saving.

## Question and scope

How long does a contributor or a CI job wait for the first build of [Laravel Rust](https://github.com/laravel/rust-framework), and for the edit after it? Every tool builds the facade crate's `laravel` library in the dev profile with the `database-sqlite` feature.

`main` in the data is the published release 4.11.0. `next` is an unpublished build of [`c617cfbf`](https://github.com/tuist/struo/commit/c617cfbf107716ada83a91c5b18d71db11f7a83f), which mainly changes what happens after a restore.

## Results

4 vCPUs, six rounds on January 1, 2027, 04:17 to 06:42 UTC together with the shared-crate rounds. Cache traffic has a simulated 50 ms round trip and 200 Mbit/s. "Next edit" is one more edit to the facade crate in the same checkout, a minute after the first build. Cells show the median and the range in seconds.

| Tool | Changed since the cache was filled | First build | Next edit | Downloaded from the cache |
|---|---|---:|---:|---:|
| Cargo | no cache, no edit | 39.0 (38.2 to 39.6) | 0.70 (0.69 to 0.71) | |
| Cargo | no cache, leaf edit | 39.0 (37.8 to 40.1) | 0.70 (0.69 to 0.71) | |
| Cargo, `CARGO_INCREMENTAL=0` | no cache, leaf edit | 36.2 (35.3 to 37.7) | 2.81 (2.76 to 2.83) | |
| Cargo, restored dependencies, `CARGO_INCREMENTAL=0` | leaf edit | 20.1 (19.9 to 20.4) | 2.76 (2.74 to 2.82) | 173.4 MB |
| Cargo, sccache, `CARGO_INCREMENTAL=0` | nothing | 18.0 (16.5 to 18.1) | 3.45 (3.42 to 3.49) | 296.2 MB |
| Cargo, sccache, `CARGO_INCREMENTAL=0` | leaf edit | 20.2 (19.8 to 21.7) | 3.46 (3.44 to 3.47) | 288.6 MB |
| Struo 4.11.0 | no cache, leaf edit | 38.8 (37.9 to 39.8) | 0.89 (0.88 to 0.93) | |
| Struo 4.11.0 | nothing | 1.7 (1.7 to 1.7) | 13.9 (13.8 to 13.9) | 8.9 MB |
| Struo 4.11.0 | leaf edit | 10.1 (10.1 to 10.1) | 4.55 (4.52 to 4.57) | 112.6 MB |
| Struo `c617cfbf`, unpublished | nothing | 1.7 (1.7 to 1.7) | 9.6 (9.6 to 9.7) | 8.8 MB |
| Struo `c617cfbf`, unpublished | leaf edit | 10.1 (10.0 to 10.1) | 1.17 (1.16 to 1.19) | 112.5 MB |

Within rounds, Struo 4.11.0 finished the leaf edit's first build a median 28.9 seconds before Cargo, 10.0 before restored dependencies and 10.2 before sccache. It won all six rounds against each. The median ratios are 3.87, 1.99 and 2.01.

### Edits to shared crates

Three rounds. An edit to `crates/http` rebuilds 7 workspace crates here. An edit to `crates/core`, which 16 of the other 25 workspace crates depend on, rebuilds 14. Cargo with restored dependencies always rebuilds all 22 workspace crates, so its time does not change.

| Tool | `crates/http`: first build | Next edit | `crates/core`: first build | Next edit |
|---|---:|---:|---:|---:|
| Cargo, no cache | 39.5 (38.6 to 39.6) | 0.70 | 38.5 (38.2 to 39.6) | 0.70 |
| Cargo, restored dependencies | 20.0 (19.8 to 20.1) | 2.80 | 20.0 (20.0 to 20.2) | 2.77 |
| Cargo, sccache | 25.5 (25.1 to 26.3) | 3.42 | 27.7 (27.6 to 27.7) | 3.42 |
| Struo 4.11.0, remote cache | 19.1 (18.7 to 19.3) | 5.94 | 26.4 (26.1 to 26.6) | 3.91 |
| Struo `c617cfbf`, remote cache, unpublished | 19.2 (18.7 to 19.3) | 0.98 | 26.7 (26.5 to 26.7) | 0.99 |

## Where Struo loses

- **A core edit is slower than with restored dependencies:** 26.4 seconds against 20.0, in all three rounds. After an `http` edit Struo's lead is only 0.9 seconds, and the next edit turns it into a loss of about 2.3.
- **Without a cache there is no clear difference from default Cargo.** Struo won four of six rounds here and two of six in [the run before](../2026-12-31-535006c2-release/README.md). It lost all twelve rounds used to `CARGO_INCREMENTAL=0`, which the project's CI sets and which is closer to how Struo compiles a first build. The median loss here was 2.2 seconds.
- **Every Cargo setup was faster than restored Struo 4.11.0 at the next edit, in every round.** After a leaf edit, 4.11.0 needed 3.9 seconds longer than default Cargo and 1.8 longer than restored dependencies. If later edits cost the same, its lead lasts seven edits against uncached Cargo, five against restored dependencies and about four against both caches. Only one later edit was measured. After a shared-crate restore, 4.11.0 can also recompile crates the next edit did not change: all 7 after the `http` edit, where `c617cfbf` recompiled one.
- **After an unchanged restore, the next edit takes 13.9 seconds.** The quick restore leaves dependencies in the cache, and the edit downloads them. Both builds together take 15.6 seconds, against 39.7 with Cargo.

## What these numbers leave out

- **Filling the cache.** A build of the unedited commit did it before the timer started, without the simulated delay. It took 43.5 seconds and uploaded 388.4 MB with Struo, and 46.7 seconds and 296.2 MB with sccache. Building the dependency archive's contents took 36.8 seconds.
- **How often an edit looks like this.** Of the last 500 commits, 416 changed a crate's sources or a manifest. Of those, 17 (4%) changed only the facade crate, 53 only `crates/http` and 13 only `crates/core`. Another 72 changed only `crates/database`, which was not measured. `history.json` has the counts.
- **A real network.** The proxy delays and limits cache traffic only, without TLS, packet loss or jitter. Uncached builds and sccache download crates from crates.io over the machine's real, faster connection.
- **A separate cache server.** RustFS ran on the same four vCPUs and kept its data in memory. Builds ran on disk.
- **Background work.** After an uncached or edited build exits, Struo prepares compiler state for later edits. The first build's time excludes that, and the one-minute pause lets it finish.
- **Other paths and machines.** Every clone used the same path on one machine.
- **Order.** The starting case moves every two rounds and the direction alternates, so eleven cases do not take every position in six rounds.

Six rounds support medians and ranges. They do not support percentiles or a claim that two tools are equal.

## How cached Cargo is set up

- **Restored dependencies** stands for [rust-cache](https://github.com/Swatinem/rust-cache), which the project's CI uses. An archive holds the built dependencies and the downloaded crates, without workspace crates. It uses the compression of GitHub's cache action, `zstd --long=30`. Downloading and unpacking it count. `cargo clean -p` prepares it, which may not keep exactly the files rust-cache keeps.
- **sccache** caches procedural macros (`SCCACHE_CACHE_PROC_MACROS=1`) and runs 16 jobs on the 4 vCPUs, so more downloads overlap. Both differ from its defaults. Together they made it faster here.

Using both together was measured [later that day](../2027-01-01-535006c2-both-caches/README.md): 14.6 seconds after the leaf edit, faster than either alone, and 22.0 after the `crates/core` edit. An unchanged build with restored dependencies was not measured.

The [run before](../2026-12-31-535006c2-release/README.md) used weaker settings for both, and this run replaces it.

## Correctness

- Every library contains the version string its edit should produce, and no build failed. For first builds after shared-crate edits that does not prove the edit is included, but the number of crates Struo and sccache rebuilt matches it, and Cargo with restored dependencies produced the same library as sccache.
- Uncached Struo builds reused none of their 1,158 actions. Unchanged restores reused all of them. Leaf edits reran one.
- `compiler-settings.txt` compares the `rustc` commands of one traced build each, with the same Struo binary. Both compile the same 352 crates. Optimization, editions and assertions match.
- These settings differ. Cargo compiles the 22 workspace crates incrementally. Struo names the linker explicitly for 62 crates, and omits `embed-bitcode=no` and debug stripping for 40 build scripts. It strips six procedural macro crates and their shared support library, which Cargo does not, compiles `syn` a second time with fewer features, and builds one of two `inflector` copies without debug information. Cargo also passes the project's lint settings, which Struo does not (seen in the traced commands, which are not kept), so Struo would not show those warnings. `flags.py` compares code generation settings only. The tools' libraries are therefore not identical.
- Struo's restored and uncached libraries differ in 52 bytes of crate metadata. The other 17 files inside them are identical. This was checked during the run, and the libraries are not kept. The cause is unknown.
- Not tested: reverting an edit, removing a source file, and changing compiler options or dependencies.

## Inputs

- Project: `laravel/rust-framework` at `ae98a69b4e90fe634950b6e7e59cb7366fa7c67a`, Rust 1.100.1.
- Leaf edit: `VERSION` in `src/lib.rs` gains a suffix. Shared edits: a new public function in `crates/http/src/lib.rs` or `crates/core/src/lib.rs`.
- Cargo: `cargo build --locked -p laravel-rust --lib --features database-sqlite`. Struo: `struo build cargo_laravel_rust --format json`, with `fixture.star` as the manifest.
- Struo 4.11.0 is commit `535006c234dd29853a7514995e5b19d1ad77b5b7`, the Linux download from the [release](https://github.com/tuist/struo/releases/tag/4.11.0), SHA-256 `988f59538991504c03c9c09c874f0ac95ea736f0794fbe139c71cdea4f8c8b39`.
- Struo `c617cfbf` is the Linux binary of [CI run 53047454833](https://github.com/tuist/struo/actions/runs/53047454833), stripped, SHA-256 `1704b2d5a28da9231b8d1e51815d5bc95a4314702b4382231e04054a116d8e15`.
- sccache 0.23.0, RustFS 1.1.0, Node 26.10.0.
- Machine: Ubuntu 24.04 virtual machine, AMD EPYC, 15.6 GiB of memory, builds held to 4 of 16 vCPUs. The hypervisor withheld at most 0.3% of processor time in any sample.

## Run it again

These are the two sessions, with a new results directory for each. `--server` kept the cache in memory.

```sh
B='python3 benchmarks/head-start/laravel/bench.py'
S='--server /dev/shm/lvserver --struo main=/path/to/4.11.0/struo --struo next=/path/to/c617cfbf/struo'
$B /path/to/edits $S --rounds 6 --cases cargo:same,cargo:leaf,cargo-ci:leaf,cargo-deps:leaf,sccache:same,sccache:leaf,main:same,main:leaf,main-cold:leaf,next:same,next:leaf
$B /path/to/shared $S --rounds 3 --cases cargo:http,cargo-deps:http,sccache:http,main:http,next:http,cargo:core,cargo-deps:core,sccache:core,main:core,next:core
```

Add `--rtt-ms 100` or `--mbit 1000` for another network. Then check and summarize each session with `report.py /path/to/edits/results` and `report.py /path/to/shared/results`.

## Evidence

- `summary.json` and `shared-summary.json`: medians, ranges, paired differences and ratios, requests and machine details.
- `timings.csv` and `shared-timings.csv`: every sample with its checks, connections and uploads.
- `compiler-settings.txt` and `history.json`: the output of `flags.py` and `history.py`.
- The raw build logs, cache requests and traced compiler commands are not kept in the repository. The medians can be recomputed from the samples, as [the project's README](../../README.md) shows.
- `bench.py`: the runner as it was executed. The one above it has since gained the case with both caches.
