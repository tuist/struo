---
title: "Xcode library search paths"
date: 2026-12-01
---

Struo now passes Xcode's `LIBRARY_SEARCH_PATHS` to the linker in order, including
paths that contain spaces. Editing the workspace archive selected by `-l`
invalidates the link without making shadowed or unrelated archives inputs.
