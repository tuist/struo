---
title: Fix two causes of stale builds
date: 2026-12-25
---

Struo could report an old result as up to date in two cases, in any language:

- When a source file is a symbolic link to another file in the project, editing that
  other file did not run the build again.
- When a checkout was deleted and quickly copied again to the same place on Linux,
  Struo could miss every later edit in it.

Actions that read such links run once more after the update.
