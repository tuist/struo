---
title: Share Rust results with compiler state on
date: 2026-12-25
---

With [local execution state](/guide/graph/rust#local-incremental-compilation) on,
Struo now looks for a Rust result your team or CI already built before it compiles
your crate. Only what it compiles with the state stays on your computer.

The same `struo.star` now also works with `--remote` and with a sandbox. Those builds
use the ordinary commands and share their results, where they used to stop with an
error.

Struo no longer sets `RUSTC_BOOTSTRAP` for these builds, which a crate could read. A
second checkout therefore compiles its first edit without the first checkout's state.
