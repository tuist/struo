---
title: Resolve SOURCE_ROOT in Xcode script paths
date: 2026-12-31
---

Struo now expands `$(SOURCE_ROOT)` and `${SOURCE_ROOT}` when tracking Xcode
script inputs and outputs, including those declared in file lists. The setting
defaults to the project directory unless the project or target overrides it.
