---
title: Faster first edits in Rust projects
date: 2026-12-29
---

After you build a Rust project on Linux, Struo now compiles your crates once more
in the background. Your first edit then recompiles only what it affects instead of
the whole crate. In the Laravel Rust framework it went from 3.6 to 1.0 seconds.

The background run stops when you build again, and pauses while other programs need
the processor. It never runs in CI. Crates restored from a cache don't get one until
you build an edit to them. On macOS it is off, because it can't pause there; set
`STRUO_WARM_UP` to `1` to turn it on, or to `0` to turn it off on Linux.

See [the Rust guide](/guide/graph/rust) for details.
