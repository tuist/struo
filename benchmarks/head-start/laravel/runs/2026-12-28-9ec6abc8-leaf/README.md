# Laravel Rust leaf edit, 28 December 2026

Unpublished diagnostic. The remote cache saved 56.43 seconds at 150 ms. It won all three rounds through 400 ms, lost once at 600 ms and effectively tied at 800 ms. Savings and speedups include dependency fetching. They are medians of three paired cold-minus-remote differences and cold/remote ratios, so they need not match calculations on separate medians.

| Added RTT | Median seconds | Min–max | Paired savings (s) | Speedup |
|---|---:|---:|---:|---:|
| 0 ms | 6.520 | 5.680–10.424 | 64.458 | 7.75× |
| 10 ms | 9.164 | 5.878–9.855 | 65.027 | 8.60× |
| 50 ms | 9.973 | 9.950–13.277 | 64.909 | 6.61× |
| 150 ms | 18.450 | 17.669–18.699 | 56.432 | 4.06× |
| 400 ms | 40.816 | 39.579–41.888 | 34.066 | 1.83× |
| 600 ms | 57.298 | 56.797–58.018 | 17.584 | 1.31× |
| 800 ms | 74.306 | 74.044–74.881 | 0.001 | 1.00× |

Cold Struo took 87.703, 74.882 and 50.544 seconds. The same three builds control every row. At 800 ms the cache saved 13.397 s, saved 0.001 s and lost 23.500 s. Warm Struo took 6.973 s (6.927–7.100) and warm Cargo 1.075 s (1.072–1.198). Each warm first edit followed a separate unedited local build using the tool's incremental defaults. Each cell has three observations, too few for tail estimates. No inference that 10 ms helps or that 800 ms is a general threshold.

## Fixture and checks

See meta.json for pins and machine. Cargo metadata lists 26 workspace members and 16 dev-only references to laravel-rust. The facade is a leaf in the normal library build. Compiling without a driver initially stopped at the framework's core driver check. The fixture selects database-sqlite for both tools without changing upstream Cargo files. Only src/lib.rs changes between the seed and edit (edit.patch). The test builds the library, not a web application or the full test workspace.

The unchanged control hit 1,196 actions and matched the seed hash. All 21 edited restores logged remote graph reuse, 736 remote-bundle lookups and 1,195 hits. Only cargo_laravel_rust:rustc missed. All three cold builds missed 1,196 times. The runner checked the version string in each library's metadata after timing. Remote edited archives agreed with each other but differed from cold archives, so no byte reproducibility claim. A separate clean replay at 25 ms compiled a Rust const assertion against the restored library: laravel::VERSION matched 0.7.0-leaf byte for byte and the original 0.7.0 assertion failed. These checks do not cover other behavior, wider edits or in-place reverts.

At a fixed source path, measure.sh removed target, .struo, XDG state and local cache for each new case. Only remote cases restored a copy of the stopped server's pre-edit snapshot. Cargo metadata and toolchains were prefetched. Cold builds still ran 464 metadata fetches and 306 archive downloads and wrote local results. Times include CLI launch through exit and cache publication. No OS page cache reset. Only the cache path receives simulated latency. The comparison uses the Swift experiment's Head Start proxy with local RustFS S3 instead of the HTTP server that rejected immutable writes on Helix and Swift.

phases.csv counts each parallel interval once. Fetch windows end at the logged phase completion and span execute_ms, including local processing. Rustc windows pair local command spawn and finish for 336 crate and 43 build-script compilations. The overlap column counts simultaneous fetching and compiling. Other time includes graph resolution and build scripts outside these intervals. This is wall coverage, not CPU time, pure wire time, or an offline counterfactual.

## Replay

On Linux x86-64 with Struo's prerequisites, mise, Node, Python 3, openssl, curl, unzip and binutils, start at the pinned Struo checkout. Set `run` to this directory. Ports 18093 and 18094 must be free. Use a new output directory and invoke only replay.sh, since measure.sh resets disposable state. The default reproduces order.txt, including the unmeasured seed and controls. The measured session used the same snapshot across the smoke and matrix invocations.

```bash
mise run graph -- --version
mise exec -- bash "$run/replay.sh" /tmp/laravel-matrix
CASES='cold-1 rtt25-1 rtt25-2 cold-2 cold-3 rtt25-3' mise exec -- bash "$run/replay.sh" /tmp/laravel-25
tar xzf "$run/raw.tar.gz"
python3 "$run/summary.py" results
python3 "$run/phases.py" results
```

The archive includes stdout, stderr, proxy and session logs, times in milliseconds, metadata checks and hashes. All matrix commands exited successfully. Seed, unchanged, smoke, local base builds and the separate replay are excluded from the paired results.

## Consecutive local edits

After replay.sh, use its disposable checkout only. These scripts reset build state and overwrite src/lib.rs. Run each once per directory. Extract warm.tar.gz separately to inspect the original sequence, save controls and filtered file trace.

```bash
mise exec -- bash "$run/sequence.sh" /tmp/laravel-25
mise exec -- bash "$run/saves.sh" /tmp/laravel-25
```

Three fresh seeds per tool, retaining state within each sequence. Each library's metadata matched its suffix. Times in milliseconds, median (range). The compiler column measures Struo's rustc command including its wrapper. This session retained the session log directory and ran from the checkout, unlike the latency matrix. Compare tools within sessions only.

| Suffix | Struo | Compiler | Cargo |
|---|---:|---:|---:|
| -leaf | 5455 (4760–5932) | 4084 (3464–4605) | 830 (795–840) |
| -leag | 2092 (1982–2326) | 764 (745–779) | 783 (768–847) |
| -leah | 2069 (1925–2158) | 751 (682–782) | 833 (781–852) |

Cargo wrote incremental graphs at seed. Struo wrote none until the first edit and logged no further resets. A separate untimed revert restored 0.7.0. A new -read edit under strace -f -e trace=openat,execve opened the saved graph, work products and query cache and produced 0.7.0-read.

After a separate seed and prime, in-place saves took 1297 (1274–1412), replacements 1918 (1891–1947), and in-place plus touch -m src 1921 (1917–1944). The last two lost source history in all six logs, with 1196 completed action records versus one for each in-place save. Only one compiler command ran per edit.
