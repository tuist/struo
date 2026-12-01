---
title: Reuse Apple Clang objects after Swift implementation edits
date: 2026-12-01
---

Edits that change a source-built Apple framework binary without changing its
headers or Clang module metadata no longer invalidate downstream standalone
Clang compilations. Link actions still track the framework binary.
