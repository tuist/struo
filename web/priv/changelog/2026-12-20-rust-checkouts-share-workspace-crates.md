---
title: Checkouts on one machine share compiled workspace crates
date: 2026-12-20
---

With `[local_execution_state]` enabled, Struo used to keep each checkout's
compiled workspace crates, and every target that depends on them, to that
checkout. A second Git worktree or a fresh clone of the same commit compiled
them all again, although the machine's cache already held valid results.

Struo now stores those results under keys that name no checkout, so any
checkout on the machine that reaches the same sources reuses them, and so do
the targets that depend on them. Compiler state still stays with each
checkout, and the results still never reach a remote cache. On Helix, a
second checkout now builds in 0.9 seconds instead of 13.8 seconds. Its first
edit pays part of that back: with no compiler state yet, it takes 10.0
seconds instead of 2.9. Later edits use the state that first edit writes.
