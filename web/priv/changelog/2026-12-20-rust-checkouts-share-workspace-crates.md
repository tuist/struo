---
title: Checkouts on one machine share compiled workspace crates and seed incremental state
date: 2026-12-20
---

With `[local_execution_state]` enabled, Struo used to keep each checkout's
compiled workspace crates, and every target that depends on them, to that
checkout. A second Git worktree or a fresh clone of the same commit compiled
them all again, although the machine's cache already held valid results.

Struo now stores those results under keys that name no checkout, so any
checkout on the machine that reaches the same sources reuses them, and so do
the targets that depend on them. The results still stay in the machine's local
cache and never reach a remote cache.

To keep the first edit in a new checkout fast as well, target kinds can mark
checkout-independent compiler state portable, and Rust targets on `rustc 1.98`
and later do so using `-Z remap-cwd-prefix=.` (while keeping unstable
`#![feature(...)]` attributes disallowed on stable toolchains). When a new
checkout edits a crate with no local compiler state yet, Struo clones the
incremental state from an idle compatible checkout on the same machine into
independent files, using copy-on-write reflinks when available and falling back
to empty state if no idle donor exists.

On Helix (`rustc 1.100.1`), a second checkout builds in 1.1 seconds instead of
14.3 seconds (Cargo: 22.5 seconds), and its first edit in `helix-core` takes
4.3 seconds instead of 10.0 seconds from empty state (base: 3.5 seconds,
Cargo: 3.1 seconds). Together, cloning and making the first core edit drops
from 17.8 seconds (25.5 seconds with Cargo) to 5.5 seconds.

