---
title: Account for Swift compiler jobs in Apple builds
date: 2026-12-01
---

Apple Swift compile actions now reserve CPU slots based on the job count
passed to `swiftc`, so parallel compiler processes no longer look like
single-slot work to the build scheduler. This includes compilation deferred
by explicit module discovery. Dependency scans still use one slot.
