# Head Start: Laravel Rust

[Laravel Rust](https://github.com/laravel/rust-framework) is the Rust implementation of the Laravel web framework. We build its library with Cargo, with Cargo and a cache, and with Struo, which reads the project's Cargo manifests. Thanks to the Laravel team for making their work available.

The same runner builds two applications on [Halogen](https://github.com/halogenhq/halogen), an admin panel built on the framework, as larger projects.

The current result is the [run of Struo 4.13.0](runs/2027-01-02-606c43c9-release/README.md) on 4 vCPUs, with a simulated 50 ms and 200 Mbit/s to the cache. Medians of the first build after a fresh clone and one edit:

| | Laravel Rust, facade crate (6 rounds) | Laravel Rust, `crates/core` (3 rounds) | Halogen demo, application crate (3 rounds) |
|---|---:|---:|---:|
| Cargo, no cache | 38.1 s | 37.4 s | 188.2 s |
| Struo, no cache | 39.0 s | not measured | 176.0 s |
| Cargo, restored dependencies | 19.7 s | 19.5 s | 124.1 s |
| Cargo, restored dependencies and sccache | 14.4 s | 21.5 s | 103.3 s |
| Struo, remote cache | 10.1 s | 28.3 s | 81.6 s |

Default Cargo compiles incrementally, which slows a first build. With that off, as in CI, uncached Cargo took 35.5 seconds on Laravel Rust and beat uncached Struo in every round. It was not a case on Halogen, but one such build of the demo took 165.4 seconds, less than any uncached Struo build. Nobody has checked that both tools build the same thing on Halogen.

Edits to a crate no other library uses are the best kind of edit for Struo. At the next edit in the same checkout, default Cargo was faster than Struo in every case: 0.72 seconds against 1.22 on Laravel Rust, and 7.8 against 68.5 on Halogen's demo, where cached Cargo was faster too. The run's README has those times and what the numbers leave out. Older runs in `runs/` are mostly diagnostics of unpublished builds.

## What else to know

- **Nothing changed:** on Laravel Rust, Struo took 1.7 seconds and Cargo with sccache 17.1. Cargo with restored dependencies was not measured there. At the next edit Struo needed 9.7 seconds and Cargo with sccache 3.4, because Struo's quick restore leaves dependencies in the cache.
- **Incremental compilation:** cached Cargo runs with `CARGO_INCREMENTAL=0`, as the project's CI does. That setting alone slows uncached Cargo's next edit from 0.72 to 2.8 seconds.
- **Filling the caches** is not timed. For Laravel Rust it took 44.9 seconds with Struo.
- **The network** is simulated for cache traffic only. Crates come from crates.io over the real connection.
- **The best case is rare:** of 416 recent Laravel Rust commits that changed a crate, 17 (4%) changed only the facade crate.

## Run it

It needs Linux on x86-64, Python 3.11, Node, Git, curl, zstd, binutils, rustup and about 7 GiB of free disk, and much more for Halogen. Nothing else should run on the machine.

```sh
rustup toolchain install 1.100.1 --profile minimal
python3 benchmarks/head-start/laravel/bench.py /path/to/new-results --struo release=/path/to/struo
python3 benchmarks/head-start/laravel/report.py /path/to/new-results/results
```

Six rounds of the default cases take about 90 minutes. `--rtt-ms` and `--mbit` change the network, `--cpus` the processors and `--cases` what runs. `bench.py --help` explains each case. `report.py` refuses to summarize a run with a failed or missing build, unexpected reuse, different settings between sessions, a long pause before the next edit or much processor time withheld by the hypervisor.

The release runs keep every sample in their `*timings.csv` files, without the raw build and cache logs that the [evidence contract](../README.md#evidence-contract) asks for. `report.py` needs the results directory of a new run, so it cannot rebuild their summaries. This prints each median from those samples, to compare with the run's summary:

```sh
python3 -c '
import csv, statistics, sys
cases = {}
for row in csv.DictReader(open(sys.argv[1])):
    if row["used"] == "True":
        cases.setdefault((row["case"], row["step"]), []).append(int(row["ms"]))
for (case, step), ms in cases.items():
    print(case, step, statistics.median(ms) / 1000, "s from", len(ms), "rounds")
' benchmarks/head-start/laravel/runs/2027-01-02-606c43c9-release/leaf-timings.csv
```

`flags.py` compares the compiler settings of two traced builds. `history.py` counts which crates recent commits changed.
