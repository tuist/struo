---
title: Cold Cargo builds start compiling sooner
date: 2026-12-11
---

A Cargo workspace built from an empty cache now spends less time waiting on
the network before it compiles. Index lookups and crate downloads share one
connection per registry, run without holding a CPU slot, and no longer keep
ready compiles waiting behind them. A crate compiles as soon as its own
dependencies are ready, instead of after every package in the workspace has
been resolved, and a build script compiles without waiting for the crate's
normal dependencies.

Pass the `release` configuration token to build with Cargo's `release`
profile:

```sh
struo build --config token=release cargo
```

Target kinds can size a fetch or download's reservation with `memory_bytes`,
and can declare a dependency role with `waits = False` when the build must
complete it but the target does not read it.

See [Build with the release profile](/guide/graph/rust#build-with-the-release-profile).
