# Laravel Rust: Cargo with both caches

**Cargo with restored dependencies and sccache built Laravel Rust in 14.6 seconds after a fresh clone and an edit to the facade crate. Struo 4.11.0 with a filled remote cache took 10.2.** That is the fastest cached Cargo measured for this edit. After an edit to `crates/core`, adding sccache made restored dependencies slower: 22.0 seconds against 20.3.

The [main run](../2027-01-01-535006c2-release/README.md) measured each cache alone and left this combination out. This run adds it and repeats the cases it has to be compared with, on the same machine, network and settings. That README describes the edits, the setup and the limits, which apply here too.

Four rounds on January 1, 2027, 07:42 to 08:18 UTC, on 4 vCPUs with a simulated 50 ms and 200 Mbit/s to the cache. Cells show the median and the range in seconds.

| Tool | Edit | First build | Next edit | Downloaded from the cache |
|---|---|---:|---:|---:|
| Cargo, no cache | facade | 39.6 (39.3 to 40.0) | 0.75 (0.74 to 0.76) | |
| Cargo, restored dependencies | facade | 20.2 (20.0 to 20.3) | 2.82 (2.81 to 2.82) | 173.4 MB |
| Cargo, restored dependencies and sccache | facade | 14.6 (14.6 to 14.8) | 3.44 (3.43 to 3.47) | 243.2 MB |
| Struo 4.11.0, remote cache | facade | 10.2 (10.1 to 10.2) | 4.58 (4.56 to 4.60) | 112.6 MB |
| Cargo, restored dependencies | `crates/core` | 20.3 (20.1 to 20.4) | 2.81 (2.80 to 2.84) | 173.4 MB |
| Cargo, restored dependencies and sccache | `crates/core` | 22.0 (21.9 to 22.1) | 3.47 (3.47 to 3.48) | 188.9 MB |

Within rounds, Struo finished the facade edit a median 4.5 seconds before Cargo with both caches, which is 1.44 times as fast, and won all four rounds. Cargo with both caches then finished the next edit 1.1 seconds sooner. Struo's core edit was not repeated here. It took 26.4 seconds in the main run, slower than both Cargo setups.

sccache filled its bucket and the dependency archive came from the same build, so both match the unedited commit. Struo's filled cache and the archive for restored dependencies alone were reused from the main run. The archive downloads first, and sccache then serves the workspace crates the edit did not change.

`summary.json` has the medians, settings and checksums, and `timings.csv` every sample. The raw logs are not kept in the repository. To run it again:

```sh
python3 benchmarks/head-start/laravel/bench.py /path/to/results --server /dev/shm/lvserver --struo main=/path/to/4.11.0/struo \
  --rounds 4 --cases cargo:leaf,cargo-deps:leaf,sccache-deps:leaf,main:leaf,cargo-deps:core,sccache-deps:core
```
