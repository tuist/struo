# Native build script reservations on four CPUs

Struo's default lost all six uncached comparisons against Cargo. Setting `build_script_jobs = 1` in the Laravel fixture won three of six. The three rounds that included both Struo settings saved 15.940, 12.474 and 6.533 seconds versus the default. This is an unpublished diagnostic, not evidence of a general win over Cargo.

| Native build script jobs | Struo median (range), s | Matched Cargo median (range), s | Median paired Cargo minus Struo |
|---|---:|---:|---:|
| 4 (default) | 56.269 (53.031–87.072) | 44.261 (40.135–55.685) | −14.089 s |
| 1 | 41.539 (39.509–49.258) | 43.106 (40.135–44.647) | +0.417 s |

Read `timings.csv` in execution order. Pair cold 1–3 with Cargo 1–3 and cold 4–6 with Cargo 4–6. For the three-way confirmation, pair default cold 7–9 and one-job cold 10–12 with the same Cargo 7–9 respectively. Keep the first default sample: its download span was 13.97 s and the first bitflags compilation took 16.217 s. CPU steal was below 2% throughout. Every Struo run missed all 1,196 actions and produced the same library SHA-256. Every Cargo run fetched 296 crates. Both emitted `0.7.0-leaf`.

In cold 3 the AWS-LC and SQLite scripts ran for 11.460 and 3.053 s with no Rust compile overlapping either. The AWS-LC script had `NUM_JOBS=4`, but 25 quarter-second samples of its inherited jobserver pipe showed zero available bytes, with one `cc1` in 21 samples and none in four. The resource pool subtracts reserved slots from the shared jobserver. In cold 10 the same scripts took 12.975 and 3.195 s, overlapping 171 and 32 Rust compiler actions respectively. To check overlap in the logs, take each `local command finished` timestamp minus `duration_ms` as its start and count overlapping `rustc` identifiers. The experiment changes both the slot reservation and `NUM_JOBS`. It does not test a new scheduler or establish a safe default on larger hosts.

## Reproduce

Use the [fresh build prerequisites and workload](../2026-12-28-9ec6abc8-fresh/README.md). Ubuntu 24.04.5, x86_64 AMD EPYC, 16 vCPUs, 15.64 GiB, affinity 0–3, Rust 1.100.1. Laravel `ae98a69b4e90fe634950b6e7e59cb7366fa7c67a`, SQLite dev library, same version edit in `src/lib.rs`. Each sample starts from a fresh checkout and empty package and build caches. No remote or seed. OS caches and upstream CDNs can stay warm.

Use the optimized binary from the [download experiment](../2026-12-28-bc71b91e-downloads/README.md), source `7fd359ae1db0413814df2ae5ace02ff583845495` (unchanged at `39eed6d5e2e9c2c53768c3da5e508cc0e4347cb0`), SHA-256 `4d7ce577476cdc92feb20d1bb7c42b189b32b40f9b596bc58b09e295dd38198b`. From the repository root, with that executable at `$out/struo` in a new directory, run `mise exec -- bash benchmarks/head-start/laravel/runs/2026-12-29-39eed6d5-cold/compare.sh "$out"`. This combines the three batches originally run separately. To regenerate the CSV alone, extract `observations.tar.gz` and run the fresh experiment's `report.py results`.
