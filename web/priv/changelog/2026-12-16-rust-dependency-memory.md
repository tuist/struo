---
title: Lower memory use for Rust dependency graphs
date: 2026-12-16
---

Rust crates now share dependency paths instead of copying the full list of
sources, libraries and metadata into every crate that depends on them. Cargo
workspaces need no changes.

If you maintain a custom Starlark module, Rust crate providers now return
[transitive sets](/docs/reference/modules/providers#transitive-sets) for `transitive_sources`,
`transitive_rlibs` and `transitive_metadata`. Call `.to_list()` before
iterating over these fields or indexing them.
