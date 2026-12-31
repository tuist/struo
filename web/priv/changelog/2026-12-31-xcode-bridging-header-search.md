---
title: Find headers relative to the Xcode project root
date: 2026-12-31
---

Swift bridging headers can now import files through `$(SRCROOT)` in
`HEADER_SEARCH_PATHS`, whether the Xcode project sits at the workspace
root or in a subdirectory. Editing an included header or adding a match
earlier in the search path invalidates the cached compilation.
