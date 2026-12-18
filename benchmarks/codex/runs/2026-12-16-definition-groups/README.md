# Codex dependency grouping diagnostic (unpublished)

Sharing overlapping runs of definition inputs reduced peak driver memory from
183.8 to 175.7 MiB for CLI edits and from 241.2 to 231.2 MiB for shared edits,
including the watcher. We did not see a wall-clock improvement.

These are medians of three successive edits to the root `codex` binary, in
seconds. The harness sampled memory and compiler commands during the builds.
The runs were sequential, hours apart on the same orb. They show where to
investigate, not a paired speed comparison.

| Run | Unchanged CLI | CLI edit | Shared `build-info` edit |
| --- | ---: | ---: | ---: |
| [Cargo 1.99.1](../2026-12-16-3.5.1-memory/README.md) | 1.07 | 11.63 | 61.42 |
| [Struo before grouping](../2026-12-16-memory-sets/README.md) | 0.11 | 11.95 | 76.81 |
| Struo with grouping | 0.10 | 13.63 | 82.80 |

On the second CLI edit, Struo started the final compiler command at 2.57 s.
The command took 9.52 s, then Struo spent another 1.52 s capturing outputs
and finishing the session. On the second shared edit, that command started
at 70.87 s. The TUI crate alone ran from 48.52 to 70.55 s. None of the six
edits reset or evicted compiler state. All six edited binaries matched the
previous Struo run byte for byte, and both reverts restored the seed hashes.

The [archive](raw.tar.gz) contains the harness, worktree patch against
`a90419bd`, commands, tool versions, samples, validations and six edit logs.
We used Codex `6837a0f`, 16 CPUs, a 29.5 GiB workload limit, rustc 1.99.1,
mold 2.37.1, a 16 GiB compiler-state budget and 4 GiB cache maintenance
between rounds. The Struo release build used 16 codegen units without LTO.
Extract the archive alongside the two Cargo directories from the linked
Cargo run and pass that directory to the [memory summary script](../2026-12-16-3.5.1-memory/summarize.py).
Run the [state audit](../../audit-state.py) on each `incremental` directory.
