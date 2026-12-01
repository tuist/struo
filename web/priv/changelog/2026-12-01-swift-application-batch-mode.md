---
title: Honor Swift batch mode in Apple applications
date: 2026-12-01
---

When building Apple applications and app extensions on macOS, Struo now honors `-enable-batch-mode` in `swift_flags`. Struo supplies an output file map so the Swift compiler and linker use the same object paths. Unbatched and whole-module builds keep their existing output behavior.
