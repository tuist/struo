# Unselected Reverb enables WebSockets in a Laravel library build

Struo won four of eight fresh builds with `build_script_jobs = 1`. The first two wins did not repeat reliably: Struo won two of the six alternating confirmation pairs. Neither build tool reused local results or a remote cache. This is an unpublished diagnostic.

| Pairs | Struo median (range), s | Cargo median (range), s | Median paired Cargo minus Struo |
|---|---:|---:|---:|
| 1–8, one native script slot | 48.869 (40.992–58.075) | 50.225 (41.465–54.059) | −0.573 s |
| 3–8, confirmation subset | 52.236 (40.992–58.075) | 50.938 (41.465–54.059) | −1.717 s |
| 10–11, also `frontend_threads = 2` | 51.315 (45.944–56.686) | 47.540 (44.850–50.229) | −3.776 s |

`timings.csv` lists all runs in order. The two largest swings went opposite ways: Struo lost 16.61 s with 6.93% CPU steal against Cargo's 0.42%, then won 11.68 s with 1.09% against 4.59%. This shared machine did not stay quiet. All Struo actions missed. Both tools emitted `0.7.0-leaf`. The eight standard Struo libraries matched byte for byte. The two experimental compiler-thread builds had different hashes from each other, so no byte parity claim applies there. No runtime test here.

## One unrelated feature explains 16 extra package versions

Each standard Struo build compiled 306 distinct external package versions versus Cargo's 290. Cargo downloaded 296 archives, including six it didn't compile. Cargo's Axum fingerprint in pair 8 excludes `ws`; Struo's compiler dependency file includes `extract/ws.rs`. Only the unselected Reverb member requests `axum/ws`. Struo seeds feature resolution from every workspace member. Removing just that request in a disposable checkout (case 9) removed the file and all 16 extra package versions, reducing 1,196 actions to 1,158. This changed the manifest and library hash. Do not use that timing as a speedup or the edit as a fix. Reverb needs WebSockets when selected.

The 16 compiler durations sum to a median 3.745 s per build. They overlap each other and other work. This does not predict elapsed savings. Resolve features for the requested roots and check the selected library, Reverb, and both together before interpreting a new comparison.

## Reproduce

Use the [previous uncached setup](../2026-12-29-39eed6d5-cold/README.md) and `jq`. Laravel `ae98a69b4e90fe634950b6e7e59cb7366fa7c67a`, SQLite dev library, `src/lib.rs` version edit, Rust 1.100.1, Ubuntu 24.04.5 x86_64 AMD EPYC, 16 vCPUs pinned to 0–3, 15.64 GiB RAM. Struo source `39eed6d5e2e9c2c53768c3da5e508cc0e4347cb0`, same optimized executable as the previous run, SHA-256 `4d7ce577476cdc92feb20d1bb7c42b189b32b40f9b596bc58b09e295dd38198b`. Fresh local clone and empty home for every command, downloads included, clone excluded, OS and CDN caches uncontrolled. Both tools use their own incremental defaults.

Run `mise exec -- bash compare.sh "$out"` with the binary at `$out/struo` in a fresh directory. The script combines the batches and captures the Axum evidence before resetting the checkout. To reanalyze the retained data from this directory:

```bash
tar -xzf observations.tar.gz
python3 scope.py results
sed 's/== 1196/== (1158 if case == "cold-9" else 1196)/' ../2026-12-28-9ec6abc8-fresh/report.py | python3 - results
```

## Switching from the library to the workspace

`selections.tar.gz` contains a separate diagnostic, not timed samples. On the same edited checkout, use Cargo 1.100.1 with `RUSTC_BOOTSTRAP=1` only for `-Z unstable-options --unit-graph`. Use `build --locked` with `-p laravel-rust --lib --features database-sqlite` (leaf), `-p laravel-rust-reverb --lib` (reverb), both packages with `--lib --features laravel-rust/database-sqlite` (both), or `--workspace --features laravel-rust/database-sqlite` (workspace). Use `test --locked` with the leaf arguments for test. Compare the units' features with `struo-features.json`, extracted from the settled Struo graph after `build --all`. The leaf inventory request failed on incomplete deferred definitions after producing the library. `--all` also selected dev targets and ran out of disk after graph resolution, so this checks definitions, not a successful full Struo build.

Cargo selects Axum `ws` and futures-util `sink` for Reverb, both and workspace. The leaf needs neither. Its tests select `multipart` without `ws`, and `rstest`. Struo includes `ws` in both Axum variants. The build dependency `cc` uses `parallel` in all selections.

Run Cargo normally with `--offline --message-format=json` and the build arguments above, leaf then workspace, with packages fetched and the same initially empty target directory. Of 384 workspace `compiler-artifact` records, 328 were fresh, 23 were new targets and 33 non-fresh records matched an earlier `(package_id, target.name, target.kind)` across 32 packages. Eleven of the 33 were external. Only Axum, futures-util and syn showed a feature set absent from the prior records for that target. This includes host variants and downstream changes. It is not a count of Struo misses or an attribution of all 33 to `ws`.
