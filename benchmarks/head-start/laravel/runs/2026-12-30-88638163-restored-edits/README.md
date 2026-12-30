# Edits after restoring Laravel Rust from a remote cache

How long each edit takes in a fresh clone whose first build came from a remote cache.

- Before: Struo `88638163`. After: `25c5145b`, which stops asking the remote cache about
  dependencies an edit doesn't read. Both are unpublished local release builds.
- Project: `laravel/rust-framework` at `ae98a69b4e90fe634950b6e7e59cb7366fa7c67a`,
  target `cargo_laravel_rust`. Edits change `VERSION` in `src/lib.rs`.
- Cache: `struo cache serve` behind a proxy that adds 50 ms per round trip and allows
  200 Mbit/s. Every checkout starts without local results, from the same seeded cache.
- The order of the binaries alternates between rounds.

## Linux (`data/edits50.jsonl`, 4 rounds)

A virtual machine with 16 vCPUs (AMD EPYC) and 16 GB, `rustc 1.100.1`. The host withheld
at most 0.2% of processor time in any step. Medians and ranges in ms.

| Build | Before | After | Paired difference | Requests |
|---|---:|---:|---:|---:|
| Unchanged, restored | 4,264 (4,251 to 4,956) | 4,258 (4,236 to 4,265) | -15 | 469, 469 |
| First edit | 21,891 (21,683 to 22,034) | 10,094 (9,933 to 10,781) | -11,852 | 2,150, 377 |
| Edits 2 to 5 | 6,402 (6,339 to 6,569) | 1,280 (1,253 to 1,471) | -5,117 | 798, 17 |
| Next edit, remote cache turned off | 23,511 (23,283 to 24,072) | 23,461 (23,026 to 23,925) | -116 | 0, 0 |
| Edit after that | 772 (760 to 788) | 777 (754 to 794) | +3 | 0, 0 |
| Unchanged again | 30 (28 to 30) | 29 (28 to 29) | -1 | 0, 0 |

The paired difference is the median over rounds of the difference between round medians.

## macOS (`macos/hint.jsonl`, 9 rounds, edits in the first 3)

A virtual machine with 8 vCPUs (Apple M5 Pro) and 16 GB, macOS 27.2.1. The `hint` rows are
the committed version.

| Build | Before | After | Paired difference | Rounds |
|---|---:|---:|---:|---:|
| Unchanged, restored | 5,351 (5,255 to 5,503) | 5,325 (5,226 to 5,576) | -13 | 9 |
| First edit | 12,591 (12,588 to 12,820) | 9,382 (9,359 to 9,596) | -3,232 | 3 |
| Edits 2 and 3 | 4,772 | 1,244 | -3,552 | 3 |

The `new` rows are an earlier version that waited for the disk after saving each registry
answer. Its unchanged restores were 244 ms slower (paired median of 9) and up to 1,859 ms.
`macos/edits.jsonl` has 4 rounds of that version with more edits. There an edit sent 3
requests instead of 467.

## The warm-up does not slow these edits (`data/warm-up.jsonl`, 8 rounds, Linux)

Release builds, order rotated every round, medians in ms. `01990f83` is the commit before
the warm-up. It has its own seeded cache, because its built-in rules differ.

| Build | `01990f83` | `88638163` | `88638163`, warm-up off | `25c5145b` |
|---|---:|---:|---:|---:|
| Unchanged, restored | 4,193 | 4,279 | 4,170 | 4,222 |
| First edit | 21,912 | 21,885 | 21,894 | 10,098 |
| Second edit, 1 s later | 6,492 | 6,487 | 6,499 | 1,366 |
| Third edit | 6,403 | 6,504 | 6,394 | 1,295 |

Paired medians for the first edit: `88638163` against `01990f83` +114 ms, against warm-up
off +21 ms. The first three columns sent the same requests. No warm-up was running or queued
before or after any build. The host withheld at most 8.5% of processor time in a step.

## Why the first edit was slower on Linux than on macOS (`data/linux-gap.jsonl`, 3 rounds)

`88638163` on Linux, medians in ms:

| Setup | First edit | Second edit |
|---|---:|---:|
| Default | 22,610 | 6,823 |
| File watcher off (`STRUO_CHANGE_TRACKER=0`), as on macOS | 12,497 | 4,471 |
| Existence checks answered without the 50 ms delay | 13,047 | 4,504 |
| Cache server from `88638163` instead of 4.9.0 | 22,529 | 6,798 |

With the file watcher, Linux sent 1,364 existence checks (HEAD) in the first edit and 333 in
later ones. Without it, Linux sent none and took about as long as macOS (12,591).

## Limits

- One project, one leaf file, one network profile.
- The first edit still downloads about 110 MB, which takes about 4.5 s at 200 Mbit/s.
- Turning the remote cache off makes Struo rebuild what it never downloaded.

## Run again

The scripts expect the lab that `scripts/lab.py` and `macos/mac.py` describe, with the
binaries next to them. The first argument is the round trip in ms, the second the rounds.

```sh
python3 edits.py 50 4 > edits50.log
python3 show.py edits50.log
```
