---
title: Incremental Rust edits with common unstable rustc options
date: 2026-12-19
---

Struo used to keep no incremental compiler state for a crate whose rustc
flags held any unstable `-Z` option. A nightly workspace that sets
`-Znext-solver=no` in its rustflags therefore recompiled each edited crate
from scratch. Struo now keeps incremental state with `-Znext-solver`,
`-Zthreads`, `-Zshare-generics`, `-Zmacro-backtrace`, `-Ztrack-diagnostics`
and `-Zunstable-options`, and starts from new state when their values change.
On Helix with `-Znext-solver=no`, edits now take about a third as long as
before. Other `-Z` options still keep a crate stateless.
