---
title: Fix simulator selection for shells without a default search path
date: 2026-12-13
---

Apple simulator tests now find the system utilities needed to select a
simulator even when the shell has no default search path. An explicit
`STRUO_APPLE_SIMULATOR_UDID` still bypasses simulator lookup.
