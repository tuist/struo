---
title: Pin the crates of Rust targets you declare
date: 2026-12-22
---

`cargo_dependencies` now resolves and downloads registry and Git crates itself,
and `struo lock` pins them. Before, it needed a vendored copy of every crate and a
metadata snapshot made with Cargo, refreshed after each change.

Remove `metadata_file`, `host_metadata_file` and `vendor_dir` from the target and run
`struo lock`. The first run imports the versions in your `Cargo.lock`.

Git crates whose repository has a submodule with absolute symbolic links, such as
a root filesystem, now build too. Struo leaves those links out.
