# Head Start: Laravel Rust

[Laravel Rust](https://github.com/laravel/rust-framework) is the Rust implementation of the Laravel web framework. We build its library with Cargo, with Cargo and a cache, and with Struo, which reads the project's Cargo manifests. Thanks to the Laravel team for making their work available.

The current result is the [run of Struo 4.11.0](runs/2027-01-01-535006c2-release/README.md) on 4 vCPUs, with a simulated 50 ms and 200 Mbit/s to the cache. Medians of the first build after a fresh clone and one edit:

| | Edit to the facade crate | Edit to `crates/core` |
|---|---:|---:|
| Cargo, no cache | 39.0 s | 38.5 s |
| Struo, no cache | 38.8 s | not measured |
| Cargo, sccache | 20.2 s | 27.7 s |
| Cargo, restored dependencies | 20.1 s | 20.0 s |
| Cargo, restored dependencies and sccache | 14.6 s | 22.0 s |
| Struo, remote cache | 10.1 s | 26.4 s |

The row with both caches comes from [four rounds later that day](runs/2027-01-01-535006c2-both-caches/README.md), in which the repeated first builds took the same time within 2%. Times quoted from that run alone differ slightly from this table.

The facade crate is the best case for Struo, because no other library uses it. Without a cache there is no clear difference from default Cargo, and every Cargo setup was faster than restored Struo at the next edit in the same checkout. The run's README has those times and what the numbers leave out. Older runs in `runs/` are mostly diagnostics of unpublished builds.

## What else to know

- **Nothing changed:** Struo took 1.7 seconds and Cargo with sccache 18.0. Cargo with restored dependencies, with or without sccache, was not measured there. At the next edit Struo needed 13.9 seconds, because the quick restore leaves dependencies in the cache.
- **Incremental compilation:** cached Cargo runs with `CARGO_INCREMENTAL=0`, as the project's CI does. That setting alone slows uncached Cargo's next edit from 0.70 to 2.8 seconds. It also speeds up uncached Cargo's first build to 36.2 seconds, a median 2.2 seconds faster than uncached Struo.
- **Filling the caches** is not timed. It took 43.5 seconds with Struo.
- **The network** is simulated for cache traffic only. Crates come from crates.io over the real connection.
- **The best case is rare:** of 416 recent commits that changed a crate, 17 (4%) changed only the facade crate.

## Run it

It needs Linux on x86-64, Python 3.11, Node, Git, curl, zstd, binutils, rustup and about 7 GiB of free disk. Nothing else should run on the machine.

```sh
rustup toolchain install 1.100.1 --profile minimal
python3 benchmarks/head-start/laravel/bench.py /path/to/new-results --struo release=/path/to/struo
python3 benchmarks/head-start/laravel/report.py /path/to/new-results/results
```

Six rounds of the default cases take about 90 minutes. `--rtt-ms` and `--mbit` change the network, `--cpus` the processors and `--cases` what runs. `bench.py --help` explains each case. `report.py` refuses to summarize a run with a failed or missing build, unexpected reuse, different settings between sessions, a long pause before the next edit or much processor time withheld by the hypervisor.

The three runs of Struo 4.11.0 keep every sample in their `timings.csv` files, without the raw build and cache logs that the [evidence contract](../README.md#evidence-contract) asks for. `report.py` needs the results directory of a new run, so it cannot rebuild their summaries. This prints each median from those samples, to compare with the run's summary:

```sh
python3 -c '
import csv, statistics, sys
cases = {}
for row in csv.DictReader(open(sys.argv[1])):
    if row["used"] == "True":
        cases.setdefault((row["case"], row["step"]), []).append(int(row["ms"]))
for (case, step), ms in cases.items():
    print(case, step, statistics.median(ms) / 1000, "s from", len(ms), "rounds")
' benchmarks/head-start/laravel/runs/2027-01-01-535006c2-release/timings.csv
```

`flags.py` compares the compiler settings of two traced builds. `history.py` counts which crates recent commits changed.
