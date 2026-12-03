---
title: "Validate macOS builds without watcher shortcuts"
date: 2026-12-03
---

macOS builds now validate against the filesystem instead of trusting an
unchanged filesystem watcher position. The watcher can deliver its
synchronization marker before earlier changes in other directories, so the
marker cannot safely authorize skipping input or output checks.

This conservative fallback applies even when `STRUO_CHANGE_TRACKER=1` is set.
Unchanged macOS builds can take longer. Action caching remains enabled, and
Linux keeps its existing watcher fast path.
