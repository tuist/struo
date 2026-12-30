# Restoring Laravel Rust from a remote cache, and the edits after it

How two changes on top of `25c5145b` affect fresh clones that use a remote cache.

- `741607cc` reuses targets that declare files their actions never read.
- `f22e2c82` downloads only what a build reads when it has to resolve the graph again.
- Project: `laravel/rust-framework` at `ae98a69b4e90fe634950b6e7e59cb7366fa7c67a`,
  target `cargo_laravel_rust`. Edits change `VERSION` in `src/lib.rs`.
- Cache: `struo cache serve` (4.9.0 on Linux) behind a proxy that adds 50 ms per round
  trip and allows 200 Mbit/s, unless a table says otherwise. Every checkout starts without
  local results, from the same seeded cache.
- All binaries are local release builds, unpublished. Their order rotates every round.
- Linux: 16 vCPUs (AMD EPYC), 16 GB, `rustc 1.100.1`. macOS: 8 vCPUs (Apple silicon), 16 GB.

## Against `main` and Cargo on Linux (`data/compare.jsonl`, 4 rounds)

`main` is `88638163`, `fix` is `25c5145b`, `final` is `f22e2c82`. Medians in ms.

| Build | `main` | `fix` | `final` | Cargo | `final` minus `main`, paired | Rounds won |
|---|---:|---:|---:|---:|---:|---:|
| Restored, unchanged | 4,790 | 4,973 | 4,966 | | +204 | 1/4 |
| Restored, first edit | 22,696 | 10,886 | 9,524 | | -13,126 | 4/4 |
| Restored, later edits | 6,836 | 1,637 | 1,056 | | -5,890 | 4/4 |
| No remote cache, cold | 55,352 | 54,720 | 54,731 | 61,810 | +358 | 2/4 |
| No remote cache, first edit | 1,208 | 1,168 | 1,244 | 908 | +2 | 2/4 |
| No remote cache, later edits | 934 | 952 | 941 | 942 | +8 | 2/4 |
| Unchanged in place | 19 | 19 | 19 | 130 | -1 | 3/4 |

The host withheld about 48% of processor time during most cold builds and about 7% during
local edits, so read these times as comparisons only. On a quiet host the same cold build
takes about 25 s with Struo.

The largest process peaked at 1,098 MiB with `main` and 1,088 MiB with `final` in cold
builds, 171 MiB with both in unchanged restores, and 802 and 812 MiB in first edits.

The 204 ms on unchanged restores did not repeat. Ten rounds without network delay on a quiet
host (`data/no-delay.jsonl`) took 750 ms with `main`, 749 with `fix` and 751 with `final`.

## A cache filled by another Struo version

The cache was filled by `01990f83`, whose built-in rules differ, so each restore resolves the
graph again. Medians in ms.

| | Linux before | Linux after | macOS before | macOS after |
|---|---:|---:|---:|---:|
| Restore, unchanged | 29,490 | 17,165 | 31,278 | 20,011 |
| First edit | 4,850 | 9,995 | 7,885 | 9,967 |
| Both | 34,437 | 27,160 | 39,255 | 29,849 |
| Later edits | 1,168 | 1,150 | 4,702 | 1,332 |
| Downloaded by the restore | 393 MB | 59 MB | 353 MB | 59 MB |

Linux: `data/other-version.jsonl`, 3 rounds, early builds of `741607cc` before and
`f22e2c82` after. macOS: `macos/cross.jsonl`, 5 rounds, `88638163` before and `f22e2c82`
after. Every round of the restore improved. The library was the same in all 6 Linux restores.
The first edit takes longer because it now downloads what the compiler reads.

With a cache filled by `main`, macOS restores took 5,197 ms before and 5,220 after, first
edits 13,501 and 10,087, and later edits 4,696 and 1,300.

## More requests at once (`data/requests-at-once.jsonl`, 3 rounds, Linux)

Struo sends at most 8 requests at a time to an HTTP cache and 64 to object storage. These
runs used `f22e2c82` with the limit read from `STRUO_EXP_TRANSFERS`, a temporary patch.
Medians in ms.

| Requests at once | 50 ms: restore | 50 ms: other version | 10 ms: restore | 10 ms: other version |
|---:|---:|---:|---:|---:|
| 8 (today) | 4,194 | 16,246 | 1,651 | 5,702 |
| 16 | 2,715 | 12,592 | 1,340 | 4,963 |
| 32 | 1,988 | 10,972 | 1,193 | 4,664 |
| 64 | 1,629 | 10,221 | 1,138 | 4,556 |

First edits did not change. They wait for bandwidth and the compiler.

A server that runs out of connections refuses new ones, and the build then fails.
`data/connection-limit.txt` shows this with a server limited to 24 connections: 8 requests at
once succeeded, 32 and 64 failed.

## Limits

- One project, one leaf file.
- `scripts/lab.py` expects binaries, `proxy.mjs` and `fixture.star` in `~/.cache/prof` and a
  Laravel Rust checkout in `/dev/shm/lab/source`.
