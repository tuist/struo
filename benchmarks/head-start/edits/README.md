# Edit speed against Cargo: unfinished work

This draft branch keeps what a later attempt needs. It is not for `main`.
All times are seconds on one 4-processor-pinned Tuist Linux sandbox. Compare
figures only within one run: the machine's speed changed between runs.

## Where it stands

Halogen ties with Cargo. Laravel Rust and a tiny project do not: Cargo wins.

| Edit | Build | Cargo | Struo |
| --- | --- | --- | --- |
| Halogen demo, 10 s apart / back to back | 0aaffe346 | 8.27 / 7.91 | 8.23 / 8.09 |
| Halogen shop, 10 s apart / back to back | 7f5e44ae2 | 3.97 / 4.13 | 4.04 / 4.11 |
| Laravel leaf, 5 s apart / back to back | 0aaffe346 | 0.690 / 0.689 | 0.742 / 0.743 |
| Laravel `crates/core`, 5 s apart / back to back | 0aaffe346 | 3.40 / 3.37 | 3.84 / 3.78 |
| Tiny, 5 s apart / back to back | 0aaffe346 | 0.051 / 0.048 | 0.088 / 0.085 |
| Laravel leaf, 5 s apart / back to back | a99b7fcdb | 0.772 / 0.781 | 0.887 / 0.867 |
| Laravel `crates/core`, 5 s apart / back to back | a99b7fcdb | 3.39 / 3.31 | 3.92 / 4.00 |

a99b7fcdb is the series after its rebase onto 5ce3939a4. In the same run the
build before the rebase (`c11`, 48dc59203) took 0.882 / 0.850 for the leaf and
3.93 / 3.85 for the core edit. The last two engine fixes on `main` (4d097acb7,
587f51cf9) were not timed.

## Laravel Rust leaf edit: the remaining 0.05 to 0.1 s

What is known is partial. No run has a full breakdown of Struo against Cargo.

- In one log, loading took about 42 ms before the target's analysis began. Of
  that, reading the stored graph took 14 ms.
- In a CPU profile, checking the dependency snapshot was the largest named cost.
- Under `strace`, which slows everything, the time after the last cache write
  held 3,217 `statx` and 680 `getdents64` calls on the main thread.
- The same compiler command took 0.69 s alone and 0.80 s under Struo on an
  earlier build. The cause was not found. The jobserver was ruled out.

Ideas nobody has tried:

- Keep one record for all dependencies instead of about 1,300 (an estimate).
- Skip walking unpacked crate folders that the file watcher reports unchanged.
  The risk is a write by another program that the watcher reports late.
- Walk the receipt's folders while outputs are hashed.

Tried and dropped: starting the compiler before dependencies are checked
(`draft/early-start`), asking host commands side by side
(`draft/probes-at-once`), huge memory pages (mixed results), writing outputs to
memory first (slower).

## Freeing the old library's memory: `draft/drop-old-copy`

a7467fb87 asks Linux to drop the old 1.7 GB library from memory when the
compiler starts. Dropped because a side-by-side run showed no gain.

- On its own against Cargo, 8 rounds (`cmp3.log`): 9.15 against 9.25 when 10 s
  apart, 8.98 against 9.50 back to back. This run has no build without the change.
- The compiler command alone wrote the library in 1.8 to 2.0 s instead of 2.2 to
  2.4 s while memory was short (`aside.log`). With memory free there was no gain.
- Problem: Linux must write a recent file to disk before it can drop it. In
  `aside0.log` that took 1.1 to 3.2 s for a library written moments before. The
  commit skips files younger than 5 s, but Linux can hold unwritten data for
  about 30 s. A reviewer suggested 60 s. Nobody has timed that.

## Saving compiler state in the first build: `draft/state-first-probe`

ce4c3595b is for measuring only, and includes the memory change above. It makes
a first build outside CI compile with the state that edits need. Halogen demo
without a remote cache (`first.log`), median and range of 3 rounds:

| Build | First build | Edit 60 s later | Edit 10 s after that |
| --- | --- | --- | --- |
| Cargo | 220.3 (191.1 to 224.4) | 8.8 (8.7 to 9.4) | 8.8 (8.5 to 9.7) |
| Struo 48dc59203 | 195.9 (189.1 to 199.0) | 75.0 (73.1 to 75.4) | 8.7 (8.7 to 9.0) |
| Struo with the probe | 210.9 (210.4 to 211.6) | 8.9 (8.9 to 9.4) | 9.1 (8.6 to 9.1) |

Problem: a crate compiled with that state cannot go into the shared cache, so a
team would lose those results. Pedro has not decided. The recommendation is to
do it only when no shared cache is configured. Another idea, not built: let an
edit wait for a background preparation that is nearly done instead of stopping it.

## Files

- `bench/`: runners and their printed timings. `small.py` times Laravel Rust and
  the tiny project, `edits.py`, `cmp3.py` and `hp2.py` time
  Halogen, `first.py` times first builds. `hole.py` and `record_hole2.py` look for
  stale results and must be run after every engine change.
- `compiler/`: experiments with the compiler command alone.

The scripts expect `/workspace` laid out as on the sandbox, which no longer
exists. `small.py` creates its own checkouts. The Halogen scripts need a checkout
in `/workspace/w` and one per build in `/workspace/w-NAME`, and builds in
`/workspace/struo-NAME`. Unset `CI` and `CARGO_INCREMENTAL` first.
