---
title: Faster Rust edits by default
date: 2026-12-25
---

Struo now lets the Rust compiler reuse its own work when you edit a crate you have
built before, without a setting. In the [Helix](https://helix-editor.com) editor, a
rebuild after a one-line edit went from 6.1 to 2.3 seconds in its largest crate, and
from 9.7 to 3.8 seconds in the crate most others use. The first edit in a checkout
takes one to two seconds longer.

Struo still looks first for a result your team or CI already built. First builds, CI,
`--remote` and sandboxed builds compile in full and share what they build. Edits you
compile with the compiler's earlier work stay on your computer. The files take up to
about 10 GiB in each workspace, and
[`local_execution_state(enabled = False)`](/guide/graph/rust#local-incremental-compilation)
turns this off.

If you already had `local_execution_state(enabled = True)`, two things change for Rust.
Your builds now use results from the shared cache. Struo also no longer sets
`RUSTC_BOOTSTRAP`, which a crate could read, so a second checkout compiles its first
edit in full.

The same `struo.star` now also works with `--remote` and with a sandbox. Those builds
used to stop with an error when the setting was on.
