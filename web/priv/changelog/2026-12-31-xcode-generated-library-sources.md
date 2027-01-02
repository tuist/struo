---
title: Build Xcode libraries before generated Swift files exist
date: 2026-12-31
---

Xcode libraries and frameworks can now build from a clean checkout when a
script generates a Swift file in Compile Sources. Struo skips missing declared
outputs when scanning for test imports and still reads existing files.
