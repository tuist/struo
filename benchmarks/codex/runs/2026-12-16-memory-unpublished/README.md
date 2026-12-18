# Warm Codex edits, unpublished Struo build

The full build used less memory at the median on both edits. The driver alone, including Struo's change tracker, still used more. Each value is the median of three sampled peak proportional set sizes in MiB. The driver and tree peaks can occur at different times.

| Edit | Struo tree | Cargo tree | Struo driver | Cargo driver |
| --- | ---: | ---: | ---: | ---: |
| CLI entry point | 7,459 | 7,690 | 227 | 226 |
| Shared `build-info` | 7,403 | 7,570 | 304 | 253 |

The [ranges](summary.txt) overlap for shared edits. One Struo sample reached 7,633 MiB, above all three Cargo samples. At the tree peak, rustc and mold also used different amounts of memory. The tree difference cannot be attributed to the driver alone.

We reused the [Cargo samples, harness and method](../2026-12-16-3.5.1-memory/README.md) from the same 16-CPU Linux orb, with the same 29.5 GiB limit, Codex revision, rustc 1.99.1, mold and edit patches. We built Struo from `a90419bd` plus the archived source patch with release optimizations, LTO disabled and 16 codegen units. We prepared the checkout with the new binary before sampling. These runs were sequential, not paired, and don't measure cold builds or establish a speedup.

No edited compiler state reset. The first shared edit evicted 34 other state directories under the 16 GiB disk budget. None belonged to the 41 families committed in any of the three shared edits. The workload hit its cgroup memory limit during both sequences without an OOM kill.

To check the results, extract `cargo-cli` and `cargo-build-info` from the [baseline archive](../2026-12-16-3.5.1-memory/raw.tar.gz) and [the new Struo samples](raw.tar.gz) into the same directory. Run the baseline [summary script](../2026-12-16-3.5.1-memory/summarize.py) with that directory as its argument. It verifies identical patches, unique changed binaries, embedded markers and restoration of each original binary hash. The archive includes the six edit session logs for the [state audit](../../audit-state.py).
