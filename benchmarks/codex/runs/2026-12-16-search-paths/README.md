# Codex compiler search paths (unpublished)

Struo finished the CLI edit sooner at the median. Cargo finished every shared
edit sooner. Removing redundant dependency directories changed few arguments
on the largest compiler commands, so we can't attribute the CLI result to it.

Seconds, three successive edits per scope. The last column includes the time
for Struo's separate cache collection after each edit, added before taking
the median. Cargo used its own retention policy.

| Root `codex` build | Cargo | Struo | Struo with collection |
| --- | ---: | ---: | ---: |
| Unchanged before CLI edit | 1.05 | 0.10 | No collection |
| CLI entry point | 12.45 | 11.17 | 11.97 |
| Unchanged before shared edit | 1.13 | 0.11 | No collection |
| Shared `build-info` library | 64.06 | 81.33 | 81.68 |

CLI times were 14.76, 12.45 and 10.96 s for Cargo and 11.17, 12.22 and
10.95 s for Struo. The third observations were only 12 ms apart. Shared
times were 66.58, 62.51 and 64.06 s for Cargo and 90.24, 81.33 and 76.77 s
for Struo. On the second shared edit, the final `rustc` invocation started
about 53 s after the first sampled process for Cargo and 69 s for Struo.
Most of the gap had opened before the final link.

## Which directories disappeared?

When `--extern` already names an artifact, Struo can omit its directory
unless another dependency needs it for transitive lookup. Against the
[previous run](../2026-12-16-definition-groups/README.md), the TUI went from
1,047 to 1,024 `-L` arguments, core from 918 to 900, and the binary from
1,070 to 1,069. Cargo passed 13 to the TUI. Across the 126 sampled Struo
compiler invocations, all 426 removed paths contained direct externs. Other
arguments matched, including the order of the remaining search paths.

All six edited Struo binaries matched the prior Struo hashes. Both tools
produced distinct binaries with the expected markers, passed `--version`,
and restored their own seed hashes on revert. Struo committed one compiler
state per CLI edit and 41 per shared edit without resets or budget evictions.

## How to check the comparison

We ran Struo first, then Cargo because both working sets wouldn't fit on
disk together. These are instrumented, sequential observations, not paired
trials or a cold-build comparison. The harness sampled processes and memory
about every 100 ms. It can miss short commands. We used the same Codex
revision `6837a0f`, patches, 16 CPUs, 29.5 GiB workload limit, development
profile, rustc 1.99.1 and mold 2.37.1 with 16 threads. Struo used 16 GiB of
managed compiler state and a 4 GiB cache budget. We built the CLI from
`a90419bd` plus the archived patch in release mode with LTO off and 16
codegen units. The [memory summary](summary.txt) includes Struo's watcher.

Extract [the raw run](raw.tar.gz) for the runner, commands, patches, samples,
compiler traces, validation records and Struo edit logs. Run the
[summary script](../2026-12-16-3.5.1-memory/summarize.py) on the extracted
directory and the [state audit](../../audit-state.py) on each `incremental`
directory. The timing rows use `samples.jsonl` and `maintenance.jsonl`,
excluding seeds and restore controls.
