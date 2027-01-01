# Laravel Rust and Struo 4.11.0: first run, replaced

**Use [the run of January 1](../2027-01-01-535006c2-release/README.md) instead.** A review found that this one set up cached Cargo worse than a competent user would:

- The archive of restored dependencies was compressed without `--long=30`, which GitHub's cache action uses. It was 255.6 MB instead of 173.4 MB.
- sccache did not cache procedural macros and ran only four jobs.

The corrected settings took restored dependencies from 24.0 to 20.1 seconds and sccache from 29.4 to 20.2. This run is kept because its other cases are valid and repeat closely.

| First build, leaf edit, median of six rounds | This run | January 1 |
|---|---:|---:|
| Cargo, no cache | 39.5 s | 39.0 s |
| Cargo, `CARGO_INCREMENTAL=0` | 37.5 s | 36.2 s |
| Struo 4.11.0, no cache | 39.4 s | 38.8 s |
| Struo 4.11.0, remote cache | 10.5 s | 10.1 s |

- `core` in this run's data means an edit to `crates/http`, not `crates/core`.
- The machine was suspended for about 40 minutes in round 1 and 64 in round 2. Both rounds are left out and rounds 7 and 8 replace them. That rule was written after the suspensions. Including them changes no conclusion, and their samples stay in `timings.csv` with `used` set to `False`.
- `summary.json` has the versions, checksums, machine and settings. `bench.py` is the runner this run used. `timings.csv` and `core-timings.csv` have every sample. The raw logs are not kept in the repository.
