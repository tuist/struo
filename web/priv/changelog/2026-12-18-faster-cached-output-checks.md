---
title: Faster checks of cached outputs
date: 2026-12-18
---

Builds where most targets come from the cache spend less time confirming that
their outputs are still on disk. Struo now resolves each output's location once
while it restores it, instead of again every time it considers restoring
another output alongside it. This matters most on macOS, where every build
checks every cached output. An unchanged build of a large Cargo workspace took
about half as long in our measurements.
