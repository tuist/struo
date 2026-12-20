---
title: Builds running at once in different checkouts compile each action once
date: 2026-12-20
---

When several checkouts that share a cache build at the same time, such as
agents working in parallel worktrees, each used to compile every crate it was
missing, even when another build was compiling the same crate at that moment.

Struo now runs an identical cacheable action once across those builds. The
others wait for it and restore its result, workspace crates included. Builds
whose sources differ, such as checkouts with different edits to the same
crate, do not wait for each other.

On ripgrep, five checkouts building at once from an empty cache finish in
4.0 seconds with 20 seconds of CPU time. Struo 3.1.1 took 7.6 seconds and
90 seconds of CPU time, and Cargo 6.9 seconds and 91 seconds.
