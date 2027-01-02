# Laravel Rust and Halogen: Cargo, cached Cargo and Struo 4.13.0

**With a filled remote cache, Struo 4.13.0 finished the first build after a fresh clone and an edit to one leaf crate before every Cargo setup we measured, in all three projects. The edit after it was slower than with default Cargo in all three, and far slower on Halogen's demo: 68.5 seconds against 7.8, and slower than cached Cargo too.** An edit to Laravel Rust's `crates/core` is still faster with cached Cargo.

## Question and scope

How long does a contributor or a CI job wait for the first build, and for the edit after it? We build three libraries in the dev profile:

- [Laravel Rust](https://github.com/laravel/rust-framework), the framework's facade crate, with 312 packages.
- [Halogen](https://github.com/halogenhq/halogen), an admin panel built on the framework, through its demo application with 649 packages.
- Halogen's smaller shop application.

Struo is the published 4.13.0 download. Every build is held to 4 vCPUs. Cache traffic has a simulated 50 ms round trip and 200 Mbit/s. "Next edit" is one more edit to the same crate in the same checkout, 60 seconds after the first build.

Cached Cargo runs with `CARGO_INCREMENTAL=0`, as the projects' CI does. That suits a CI job. Someone who restores dependencies and keeps editing would leave incremental compilation on, and that was not measured. Restored dependencies stand in for rust-cache; [the run of 4.11.0](../2027-01-01-535006c2-release/README.md#how-cached-cargo-is-set-up) explains that setup and its limits.

Compiler settings and features were compared on Laravel Rust only, for 4.11.0. Nobody has checked that both tools build the same thing on Halogen.

## Results

Cells show the median and the range in seconds, or only the median for shared crates. Laravel Rust has six rounds, Halogen three.

### An edit to a leaf crate

| First build | Laravel Rust | Halogen demo | Halogen shop |
|---|---:|---:|---:|
| Cargo, no cache | 38.1 (37.1 to 40.9) | 188.2 (187.9 to 196.3) | 154.7 (153.2 to 164.0) |
| Cargo, no cache, incremental off | 35.5 (33.5 to 36.2) | not measured | not measured |
| Cargo, restored dependencies | 19.7 (19.5 to 19.9) | 124.1 (124.1 to 127.5) | 93.9 (91.2 to 99.4) |
| Cargo, sccache | 20.1 (19.5 to 20.1) | not measured | not measured |
| Cargo, restored dependencies and sccache | 14.4 (14.4 to 14.6) | 103.3 (103.1 to 103.5) | 68.5 (67.5 to 69.3) |
| Struo, no cache | 39.0 (38.7 to 39.1) | 176.0 (175.3 to 213.3) | 147.1 (137.6 to 164.3) |
| Struo, remote cache | 10.1 (10.1 to 10.2) | 81.6 (81.5 to 83.3) | 55.4 (50.0 to 61.4) |

| Next edit | Laravel Rust | Halogen demo | Halogen shop |
|---|---:|---:|---:|
| Cargo, no cache | 0.72 (0.71 to 0.81) | 7.8 (7.7 to 13.1) | 4.0 (3.8 to 4.2) |
| Cargo, no cache, incremental off | 2.78 (2.74 to 2.79) | not measured | not measured |
| Cargo, restored dependencies, incremental off | 2.72 (2.71 to 2.75) | 53.6 (53.0 to 54.8) | 27.3 (27.0 to 29.7) |
| Cargo, sccache, incremental off | 3.43 (3.39 to 3.57) | not measured | not measured |
| Cargo, restored dependencies and sccache, incremental off | 3.37 (3.34 to 3.48) | 62.4 (61.9 to 68.0) | 32.3 (32.2 to 33.4) |
| Struo, no cache | 0.85 (0.85 to 0.89) | 69.5 (69.5 to 72.1) | 5.6 (5.3 to 7.2) |
| Struo, remote cache | 1.22 (1.20 to 1.24) | 68.5 (68.3 to 88.3) | 5.2 (5.0 to 6.1) |

| Downloaded for the first build | Laravel Rust | Halogen demo | Halogen shop |
|---|---:|---:|---:|
| Cargo, restored dependencies | 173 MB | 649 MB | 532 MB |
| Cargo, restored dependencies and sccache | 243 MB | 868 MB | 705 MB |
| Struo, remote cache | 113 MB | 395 MB | 336 MB |

Struo downloads less than half of what restored dependencies and sccache need together. At 200 Mbit/s that could explain most or all of its lead over that combination, but not over restored dependencies alone. A faster network should narrow the lead.

### Nothing changed since the cache was filled

| | Laravel Rust | Halogen demo | Halogen shop |
|---|---:|---:|---:|
| Struo, first build | 1.7 (1.7 to 2.0) | 8.8 (8.5 to 9.0) | 5.9 (5.8 to 5.9) |
| Struo, next edit | 9.7 (9.7 to 9.8) | 85.8 (85.4 to 85.9) | 52.6 (52.1 to 56.0) |
| Cargo with sccache, first build | 17.1 (16.4 to 18.2) | not measured | not measured |
| Cargo with sccache, next edit | 3.4 (3.4 to 3.5) | not measured | not measured |

Cargo with restored dependencies, alone or with sccache, was not measured without an edit.

### An edit to a shared Laravel Rust crate

Three rounds.

| | `crates/http`: first build | Next edit | `crates/core`: first build | Next edit |
|---|---:|---:|---:|---:|
| Cargo, no cache | 37.0 | 0.72 | 37.4 | 0.71 |
| Cargo, restored dependencies | 19.7 | 2.71 | 19.5 | 2.70 |
| Cargo, restored dependencies and sccache | 19.4 | 3.36 | 21.5 | 3.38 |
| Struo, remote cache | 19.3 | 1.01 | 28.3 | 1.00 |

## Where Struo loses

- **The next edit is slower than with default Cargo in every round of every case.** On Halogen's demo it is also slower than with restored dependencies (53.6 seconds) and with both caches (62.4).
- **On Halogen's demo the next edit costs a full compile of the application crate.** Struo prepares incremental state in the background after the first build. The likely cause is that this crate needs longer than the 60 seconds before the edit, and the edit stops the preparation. Laravel Rust's 1.22 seconds and the shop's 5.2 probably also depend on that idle minute. First build and next edit together take a median 150.0 seconds, against 195.9 with default Cargo, 177.6 with restored dependencies and 165.7 with both caches. Restored dependencies with incremental compilation on could match or beat that.
- **The edit after an unchanged restore is slow.** It takes 9.7 seconds on Laravel Rust, against 3.4 for Cargo with sccache and 0.72 for default Cargo, and 85.8 and 52.6 on the demo and the shop.
- **A `crates/core` edit is 8.8 seconds slower than with restored dependencies.** It took 26.4 seconds with [4.11.0](../2027-01-01-535006c2-release/README.md) and 28.3 here. The two runs are separate sessions, so that is not proof of a regression. An `http` edit shows no clear difference from cached Cargo.
- **Without a cache, Struo is not clearly faster.** On Laravel Rust it lost five of six rounds to default Cargo by about a second, and all six to Cargo with incremental off by a median 3.5 seconds. On Halogen it won two of three rounds against default Cargo, with wide ranges. Incremental off was not a case there, but the one such build that filled the demo's dependency cache took 165.4 seconds, less than any uncached Struo build. The shop's took 158.1, more than two of three uncached Struo builds.
- **The shop's lead varies.** Struo finished its first build 6.2 to 18.5 seconds before Cargo with both caches. Its shop builds got faster each round, cached and uncached, and we don't know why.

## What these numbers leave out

- **Filling the cache.** This ran without the simulated network. With Struo it took 44.9 seconds and 388 MB for Laravel Rust, 195 seconds and 1,440 MB for the demo and 154 seconds and 1,144 MB for the shop. With sccache alone it took 49.5 seconds and 296 MB for Laravel Rust. With both caches it took 194 seconds and 1,197 MB for the demo and 151 seconds and 948 MB for the shop. The builds behind the dependency archives took 42.0, 165.4 and 158.1 seconds.
- **How often an edit looks like this.** Only 4% of Laravel Rust's recent commits to a crate changed nothing but the facade crate. Halogen's history was not counted, and no edit to its shared crates was measured.
- **A real network and a separate cache server.** The proxy delays and limits cache traffic only. RustFS ran on the same four vCPUs, in memory for Laravel Rust and on disk for Halogen.
- **Smaller artifacts.** Parts of Halogen's CI build without debug information. The dev profile used here includes it, which makes every cache larger.
- **Later edits.** One edit after the first build was measured, always 60 seconds later.
- **Order.** Three rounds do not balance the order in which the cases ran.

Three and six rounds support medians and ranges. They do not support percentiles or a claim that two tools are equal.

## Correctness

Every build succeeded. Leaf edits and next edits contained the text they should. First builds after shared edits were checked only by how many crates were rebuilt. Uncached Struo builds reused nothing, unchanged restores reran nothing and leaf edits reran one action. The hypervisor withheld at most 0.42% of processor time in any sample. Compiler settings were not compared again; [the run of 4.11.0](../2027-01-01-535006c2-release/README.md#correctness) lists the differences it found on Laravel Rust.

## Inputs

- Laravel Rust `ae98a69b4e90fe634950b6e7e59cb7366fa7c67a`, Halogen `fbb94d783ddd0dfadc26b4eb65c974466eca2d30`, Rust 1.100.1.
- Struo 4.13.0 is commit `606c43c94`, the Linux download from the [release](https://github.com/tuist/struo/releases/tag/4.13.0), SHA-256 `43530639a77ee08f084125e6b7b02992ceac01f428fc9e84a6b36dd0b0a898ff`.
- Cargo: `cargo build --locked -p laravel-rust --lib --features database-sqlite`, and `cargo build --locked -p halogen-demo --lib` or `-p halogen-shop --lib` in Halogen's `rust` directory. Struo: `struo build cargo_laravel_rust`, `cargo_halogen_demo` or `cargo_halogen_shop`.
- sccache 0.23.0 with procedural macros and 16 jobs, RustFS 1.1.0, Node 22.24.0.
- Machine: Ubuntu 24.04 virtual machine, AMD EPYC, 15.6 GiB of memory, builds held to 4 vCPUs. January 2, 2027, 04:36 to 09:07 UTC.

## Run it again

```sh
B='python3 benchmarks/head-start/laravel/bench.py'
S='--struo release=/path/to/4.13.0/struo'
H='cargo:leaf,cargo-deps:leaf,sccache-deps:leaf,release:same,release:leaf,release-cold:leaf'
$B /path/to/leaf $S --server /dev/shm/lv --rounds 6 --cases cargo:same,cargo:leaf,cargo-ci:leaf,cargo-deps:leaf,sccache:same,sccache:leaf,sccache-deps:leaf,release:same,release:leaf,release-cold:leaf
mv /path/to/leaf/results /path/to/leaf-results
$B /path/to/leaf $S --server /dev/shm/lv --rounds 3 --cases cargo:http,cargo-deps:http,sccache-deps:http,release:http,cargo:core,cargo-deps:core,sccache-deps:core,release:core
$B /path/to/demo --project halogen $S --rounds 3 --cases $H
$B /path/to/shop --project halogen-shop $S --rounds 3 --cases $H
```

The runner is `bench.py` at commit `dd77e2956`. The second command reuses the caches the first one filled. Check and summarize each results directory with `report.py`. The `-timings.csv` files hold every sample and the `-summary.json` files the medians, ranges and machine details. Raw logs are not kept.
