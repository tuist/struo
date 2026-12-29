# Laravel Rust background compiler warm-up

What a background compiler run after a build does to the first edit, to an edit that
arrives early, and to a second checkout on the same machine.

- Baseline: Struo `01990f83`. New: the same commit plus the background warm-up.
- Project: `laravel/rust-framework` at `ae98a69b4e90fe634950b6e7e59cb7366fa7c67a`,
  target `cargo_laravel_rust`, edits change `VERSION` in `src/lib.rs`.
- Machine: a virtual machine with 16 vCPUs and 16 GB, `rustc 1.100.1`, local cache only.
  The host withheld up to half of the processor time in some runs, so compare pairs.
- Order alternates between the two binaries. `scripts/` has the drivers. `env.sh` and
  `lib.sh` hold the paths of the lab they ran in.

## First edit (`data/pairs.tsv`, 5 pairs, medians in ms)

| Build | Baseline | New | Paired difference |
|---|---:|---:|---:|
| Cold | 30,627 | 30,545 | +53 |
| Unchanged | 18 | 17 | -1 |
| First edit | 3,586 | 981 | -2,631 |
| Later edits | 821 | 815 | -7 |

The first edit was faster in 5 of 5 pairs. The warm-up took 27 s for 17 crates.
`pairs-recheck.tsv` repeats it on a later build under 41 to 49% withheld processor
time: 4,738 ms against 1,280 and 1,297 ms.

## Edit before the warm-up finishes

`data/early-delays.tsv` compares the same binary with the warm-up off and on, 5 pairs
per delay. The paired median differences are +19, -11, -17 and +16 ms at 0, 1, 2 and 4 s.
`data/early-after-cold-build.tsv` edits after a full compile, 4 pairs per delay: +28 ms
at 0 s and -174 ms at 2 s, with single pairs from -640 to +272 ms.

## Second checkout during the warm-up (`data/other-worktree.tsv`)

Rounds 1 to 4, medians in ms. `prev` is an earlier version that ran at the lowest
priority but never paused. `new` pauses while other programs need the processor.

| Build in the second checkout | Off | Never pauses | Pauses |
|---|---:|---:|---:|
| Cold | 25,360 | 28,591 | 25,769 |
| First edit | 1,968 | 2,432 | 1,957 |
| Later edits | 538 | 638 | 544 |

Rounds 5 and 6 are excluded: the disk filled up and first-checkout builds failed.

## Shared cache

`data/keys-first.tsv`: each binary restored everything the other one had cached, with
nothing rebuilt. `data/restore.tsv`: restoring a checkout took 922 ms against 906 ms,
paired median +4 ms over 12 pairs.

## Limits

- Peak memory was about 1,050 to 1,068 MiB (`data/memory.log`), measured on the first version.
- A checkout restored from a cache gets no warm-up, because the files its compiler needs
  are not on disk. Its first edit stays as slow as before.
- Nothing here ran on macOS. The pausing works on Linux only.
- Later changes did not repeat every run. The build that skips requests with missing
  inputs has `pairs-recheck.tsv` and `restore.tsv` only. Lint fixes and accepting `None`
  for `output_dir` came after all of these.
- Files named `first-version` are from builds without the quiet period or the pausing.
