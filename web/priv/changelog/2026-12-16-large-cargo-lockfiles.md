---
title: Cargo workspaces with large lockfiles build under default file limits
date: 2026-12-16
---

Cargo dependency discovery now allows as many registry index reads as the
lockfile needs, on top of its usual bound for unlocked selection. Workspaces
with thousands of locked registry packages no longer stop with "Cargo registry
discovery exceeds 4096 metadata observations".

Registry index reads and package downloads now share a bound derived from the
process's open-file limit. A desktop app with hundreds of locked crates, such
as one built on GPUI, no longer fails with "Too many open files" under the
macOS default limit of 256.
