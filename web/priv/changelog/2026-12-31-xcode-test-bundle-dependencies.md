---
title: Build Xcode test bundles in dependency order
date: 2026-12-31
---

When one Xcode test bundle depends on another, Struo builds the prerequisite
first. Selecting a single bundle with `struo test` runs only its tests.
Previously, Struo could reject the dependency even when building just the app.
