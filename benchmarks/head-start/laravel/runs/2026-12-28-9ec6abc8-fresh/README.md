# Laravel Rust: the first build after a fresh clone and a leaf edit

**12.59 seconds with Struo and a populated remote cache, 45.58 seconds with Cargo.** Both started with empty local caches. The simulated cache connection had a 50 ms round trip and a 200 Mbit/s cap. Struo won all five rounds, saving a median 32.73 seconds per matched edit (3.55× median paired speedup).

| First edited library build | Runs | Median total | Range (s) | Median download span |
|---|---:|---:|---:|---:|
| Cargo, crates.io | 5 | 45.581 s | 41.020–48.166 | 2.613 s |
| Struo, pre-edit cache, 50 ms and 200 Mbit/s | 5 | 12.589 s | 12.472–13.093 | 11.742 s |
| Struo, no remote | 3 | 54.488 s | 49.680–59.409 | 2.254 s |

**Cargo won all three rounds without the remote cache.** The advantage came from reusing work. Each Cargo run downloaded 296 archives (46.1 MB). Each edited restore downloaded 144.1 MB and uploaded 7.6 MB. Struo reported remote graph reuse, 736 remote bundle hits and 1,195 of 1,196 actions reused. Only `cargo_laravel_rust:rustc` missed. Someone had to populate the cache first: the two unedited seed builds took 67.08 and 64.85 seconds.

`timings.csv` contains three interleaved rounds. `replay.csv` contains two additional pairs run in a new directory with a new seed after one restore exceeded 2% CPU steal. All five pairs count above. Restricting both sides to less than 2% steal leaves rounds 1, 3, 4 and 5, with a median paired saving of 33.37 s. Paired medians compare the two builds within each round before taking the median.

## How far away can the cache be?

This separate sweep removes the bandwidth cap. Compare against the same three Cargo runs in `timings.csv` (median 43.175 s). Struo won all three through 150 ms, one at 400 ms and none at 600 or 800 ms. Against uncached Struo, the cache still won all three at 400 ms and lost all three at 600 ms. These are measured brackets, not exact crossover points.

| Added cache RTT | Median total | Range (s) | Median download span |
|---|---:|---:|---:|
| 0 ms | 4.813 s | 4.580–5.861 | 4.365 s |
| 10 ms | 5.311 s | 5.303–5.697 | 4.830 s |
| 50 ms | 9.994 s | 9.181–10.602 | 9.302 s |
| 150 ms | 19.926 s | 19.878–19.939 | 18.804 s |
| 400 ms | 45.278 s | 44.966–45.557 | 43.230 s |
| 600 ms | 66.306 s | 65.744–66.518 | 63.449 s |
| 800 ms | 86.589 s | 86.078–87.058 | 82.876 s |

## Reproduce on Linux x86-64

Download the Gist ZIP and extract it. From the directory containing `run.sh`, choose a new output directory for every run. Allow 7 GiB free. The script downloads and checks the release archives, starts a disposable local cache on ports 18093 and 18094, builds the unedited seed, verifies an unchanged restore, then measures edited builds. It leaves the results, local server data and logs in the output directory. Keep logs private: they can include local paths.

```bash
# Ubuntu 24.04 with rustup, Node 22+ and Python 3.11+ on PATH
sudo apt-get install build-essential pkg-config cmake perl libssl-dev libcap-ng0 libasound2t64 git curl unzip openssl ca-certificates
rustup toolchain install 1.100.1 --profile minimal
# One round, including an uncapped loopback reference
CASES='cargo-1 home-1 rtt0-1' bash run.sh quick
# Full three-round sweep
bash run.sh full
# Two extra pairs with a fresh seed
CASES='cargo-4 home-4 home-5 cargo-5' bash run.sh replay
# A different cache RTT, in milliseconds, without a bandwidth cap
CASES='rtt25-1 cargo-1 cargo-2 rtt25-2 rtt25-3 cargo-3' bash run.sh custom
```

Set `CPUS` if CPUs 0–3 are unavailable. `home` means a simulated 50 ms round trip and 200 Mbit/s in each direction. `rttN` adds N ms with no bandwidth limit. `cold` runs Struo without a cache server. `cargo` uses crates.io. The suffix identifies the round. See `timings.csv` for the observations and `report.py` for validation. The script checks the exact action count for this pinned project and platform. Other environments may produce a different graph.

## What the timer includes

Both commands build [Laravel Rust 0.7.0](https://github.com/laravel/rust-framework/tree/ae98a69b4e90fe634950b6e7e59cb7366fa7c67a) as a dev library with `database-sqlite`, the checked-in lockfile and the same preinstalled Rust 1.100.1 toolchain. The edit changes [laravel::VERSION](https://github.com/laravel/rust-framework/blob/ae98a69b4e90fe634950b6e7e59cb7366fa7c67a/src/lib.rs#L419) from `0.7.0` to `0.7.0-leaf`. No workspace crate has a normal dependency on the facade. Its reverse dependencies are dev-only. This is a best case for reuse. Editing a shared crate can cost more.

```bash
cargo build --locked -p laravel-rust --lib --features database-sqlite
struo build cargo_laravel_rust --format json
```

The timer runs from command launch through exit, including dependency downloads, compilation, restoration and Struo cache publication. It excludes cloning, editing, tool installation, server startup, seeding and validation. Each sample starts with a new local Git clone, home, Cargo home, temporary directory and Struo state. No `cargo fetch` or `cargo metadata` runs inside the benchmark. The script checks that `target`, `.struo`, Cargo's registry and Git home, cache and state are absent before launch. OS file caches and upstream CDNs can stay warm. Compiler flags, build planning and incremental defaults are each tool's own.

The server starts every restore from the same snapshot of the **unedited** build. `report.py` checks the remote graph and bundle events, checks that only the facade compiler missed, and verifies the version in library metadata. The unchanged restore must match the seed SHA-256. These checks do not establish bit-for-bit equivalence between tools or test the entire framework.

Download spans measure elapsed time, not pure network time. For Cargo, the interval runs from the crates.io index update to the last downloaded crate message. For Struo restores, it runs from the first cache GET to the last GET response, including gaps and processing. For cold Struo it spans the logged registry and archive fetch actions. Spans are part of the total and may overlap other work. Cargo bytes count compressed archives only. Proxy bytes count HTTP bodies, excluding headers. Do not subtract the spans to infer compiler time.

## Machine and limits

December 28, 2026. Ubuntu 24.04.5 x86-64 VM, 16 AMD EPYC vCPUs, 15.64 GiB RAM. Both clients and the local server were restricted to CPUs 0–3. Struo used its default memory budget. Cargo 1.100.1, rustc 1.100.1, [Struo 4.7.0](https://github.com/tuist/struo/releases/tag/4.7.0) from the Linux release, Node 26.10.0 and RustFS 1.1.0. `run.sh` pins release checksums. The HTTP proxy comes from [Struo Head Start](https://github.com/tuist/struo/blob/9ec6abc8f21f2535ab9f9c6d560ee55e85a69920/benchmarks/head-start/proxy.mjs).

The proxy delays each cache request by one RTT and each new connection by one additional RTT. Only cache traffic is shaped. Cargo uses the actual network to crates.io, so its download time will vary with location. This does not simulate packet loss, jitter, TLS or a separate machine. `steal_pct` records time the hypervisor withheld from the four selected CPUs. These small samples describe this machine, not production tail latency.
