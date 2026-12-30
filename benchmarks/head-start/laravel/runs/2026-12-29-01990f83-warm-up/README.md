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
- An unchanged checkout restored from a cache gets no warm-up, because the files its
  compiler needs are not on disk. Its first edit stays as slow as before: about 4 s from a
  local cache, and about 12.7 s from the remote cache measured below. When the first
  build already contains an edit, the edited crate does get one.
- The pausing works on Linux only. See below for macOS.
- Later changes did not repeat every run. The build that skips requests with missing
  inputs has `pairs-recheck.tsv` and `restore.tsv` only. Lint fixes and accepting `None`
  for `output_dir` came after all of these.
- Files named `first-version` are from builds without the quiet period or the pausing.

## macOS (`macos/`)

A separate Tuist sandbox: 8 vCPUs, 16 GB, macOS 27.2.1, Apple silicon, `rustc 1.100.1`,
local cache only for this table. Release builds of `01990f83` and `d532f165`. The warm-up ran by
default at the time, and never pauses on macOS. Medians in ms.

| Laravel Rust | Without | With | Paired difference | Pairs |
|---|---:|---:|---:|---:|
| Cold build | 50,189 | 49,658 | -711 | 5 |
| Unchanged build | 347 | 343 | -6 | 5 |
| First edit | 3,245 | 1,027 | -2,218 | 5 |
| Later edits | 1,012 | 1,016 | +4 | 5 |
| Edit 0 s after a build | 3,225 | 3,302 | +70 | 5 |
| Edit 4 s after a build | 3,259 | 1,046 | -2,214 | 5 |
| Second checkout, cold build | 36,069 | 36,790 | +900 | 5 |
| Second checkout, first edit | 1,821 | 2,149 | +321 | 5 |
| Second checkout, later edits | 744 | 796 | +55 | 5 |
| Restored checkout, build with an edit | 3,162 | 3,260 | +100 | 4 |
| Restored checkout, the edit after that | 3,400 | 1,189 | -2,206 | 4 |

The second checkout was slower in 5 of 5 pairs for both kinds of edit, so the warm-up is
off by default on macOS. It took about 23 s and peaked at 1,001 MiB of resident memory.

`programs.jsonl`: a small program with a library, a macro and a build script, and Helix's
`hx`, built, ran and had valid signatures. After each edit they printed the same as a
fresh build of the same source, including panic locations. Their bytes differ from a
fresh build, as incremental builds do without the warm-up.

`cost.txt`: warming all 17 crates reads 340 MB of dependency outputs, 112 MB compressed,
and leaves about 880 MB of state. The last crate alone reads 329 MB, 108 MB compressed.

### Remote cache at 50 ms and 200 Mbit/s (`macos/`)

Same Mac, with `struo cache serve` behind the delay proxy. Every round starts from an empty
client and the unedited seed. `d07025f9` ran with `STRUO_WARM_UP=1`. `matched.jsonl` gives
each binary a cache that the same binary filled, 3 rounds, medians in ms.

| Fresh clone, then edits | Without | With | Downloaded |
|---|---:|---:|---:|
| Unchanged build | 5,314 | 5,488 | 9.4 MB |
| First edit | 12,733 | 13,043 | 109 MB |
| Second edit, server disconnected | 46,013 | 50,818 | 0 |

The warm-up does nothing here, because the dependency outputs are not on disk after the
unchanged build. They are downloaded by the first edit, and what that edit did not need
is rebuilt when the server is gone.

`remote2.jsonl`: later edits with the server connected took 4.7 to 4.8 s in both binaries,
with 465 successful GETs and about 1 MB each. The second edit in a row without the server
took 1.0 s, so asking the server costs about 3.7 s per edit at this latency.

When the other binary filled the cache, the first unchanged restore took about 32 s and
downloaded 353 MB, in both directions. No action was rebuilt. The name of the stored
project graph includes the built-in rules and their options, which the two binaries differ
in, so the second one resolves the graph again. That also applies to the `base` rows of
`remote2.jsonl`, whose seed came from the new binary.
`remote.jsonl` has 5 more rounds of the new binary; its request and download counts add up
over the steps.

### What an edit asks the server (`linux-requests/`)

Traced on the 16 vCPU Linux machine with `struo cache serve` behind the same proxy, which
also logged paths. The second and third edit after an unchanged restore sent the same
requests, both with the released 4.9.0 and with a debug build of `01990f83`:

| Per edit | Requests | Time span at 50 ms, 4.9.0 |
|---|---:|---:|
| Read a stored crates.io index answer | 464 | 2,982 ms |
| Check that a step's saved messages still exist | 333 | 2,609 ms |
| Read the list of cached results | 1 | |

An edit took 6.6 s with 4.9.0. The Mac runs above sent only the first kind.

- After a restore, the index answers are in the cache and not on disk. The trace says "a
  recorded action output is missing or modified" for those targets, so every edit resolves
  them again.
- An index answer is shared by everyone who uses the cache, so Struo reads it from the
  server even when the computer has a copy. It keeps 8 connections open, and 464 requests
  over 8 connections at 51 ms each take about 3 s.
- After a restore that had to resolve the graph again, the answers were on disk, and edits
  sent 1 or 2 requests.

### Restoring a cache that another Struo version filled

With different built-in rules, the restore resolves the graph again and puts the libraries on
disk. The warm-up then covers only part of the workspace: 9 and 7 of 17 crates in two runs,
and not the edited crate. Struo decides which crates to warm while it is still
downloading, and leaves out those whose files have not arrived. The first edit after it took
6.1 s and later ones 2.5 s, with a debug build of the warm-up. On the Mac the first edit
took 7.3 s.

### Trying to break the warm-up (`linux-requests/stress.py`, `adv.py`)

Debug build of `5ba45bd5` plus the fix below, `output.txt` has the results.

- 60 rounds of random edits to a program, a library, a macro and an included file. 27 rounds
  ran two builds at once and 28 started during a warm-up. Every build passed and every program
  printed what its sources say.
- Killing the warm-up process outright, running or paused, also ended its compiler. The next
  edit built and had the new version.
- `rm -rf` of the checkout during the warm-up worked in 6 of 6 tries and left nothing behind.
- A process that the compiler left running could keep the warm-up alive past its one minute,
  and it ignored the next build. It now stops in both cases.
- A warm-up that finished just as a build started could keep what it had compiled. It is now
  discarded.
