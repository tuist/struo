---
title: Preserve inherited Xcode definitions for SDK-specific builds
date: 2026-12-01
---

Xcode targets that append Swift or Clang definitions with `$(inherited)` now
keep the project definitions when the SDK qualifier matches. A target assignment
without `$(inherited)` still replaces the project value.
